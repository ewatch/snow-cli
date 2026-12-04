//! Native-session CLI integration: no SN-Utils, no real keychain or instance required.
#![allow(clippy::unwrap_used, clippy::expect_used)]
mod common;
use assert_cmd::cargo::cargo_bin_cmd;
use predicates::prelude::*;
use serde_json::{Value, json};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};
const USER: &str = "6816f79cc0a8016401c5a33be04be441";
const APP: &str = "0123456789abcdef0123456789abcdef";
const UPDATE: &str = "11111111111111111111111111111111";

fn config(instance: &str) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let (dir, config_path) = common::create_temp_config(&format!(
        "default_profile='native'\n[profiles.native]\ninstance='{instance}'\nauth_method='native_session'\n[profiles.source]\ninstance='{instance}'\nauth_method='basic'\nusername='admin'\n"
    ));
    let store = dir.path().join("keychain.json");
    common::write_stored_credential(
        &config_path,
        &store,
        "native",
        "native_session",
        &json!({
            "instance":instance,"cookie_header":"JSESSIONID=initial-secret; route=node1",
            "csrf_token":"csrf-secret", "authenticated_user":"admin"
        })
        .to_string(),
    );
    (dir, config_path, store)
}
fn command(binary: &str, config: &std::path::Path, store: &std::path::Path) -> assert_cmd::Command {
    let mut cmd = if binary == "ro" {
        cargo_bin_cmd!("snow-cli-ro")
    } else {
        cargo_bin_cmd!("snow-cli")
    };
    cmd.env("SNOW_CLI_CONFIG", config)
        .env("SNOW_CLI_TEST_KEYCHAIN_STORE", store)
        .env("SNOW_CLI_ALLOW_PLAINTEXT_TEST_KEYCHAIN", "1")
        .env_remove("SNOW_SESSION_COOKIE");
    cmd
}
fn bootstrap() -> String {
    // Mirrors the actual native UI's JS string-escaped JSON.parse payload.
    let payload = json!({"output":{"isLoggedIn":true,"user":{
        "sys_id":USER,"roles":["admin","security_admin"], "elevatedRoles":["security_admin","soap"],
        "isImpersonating":false,"language":"en","timeZone":"Europe/Berlin",
        "cookie":"do-not-output", "preferences":[{"name":"secret","value":"do-not-output"}]
    },"properties":{"sessionTimeout":{"value":"90"}}}})
    .to_string();
    format!(
        "g_ck='csrf-secret'; uxGlobals.session = JSON.parse('{}');",
        payload.replace('\\', "\\\\").replace('"', "\\\"")
    )
}
fn pickers(application: &str) -> Value {
    json!({"result":{"currentDomain":{"value":"global","label":"global"},
        "currentApplication":{"sysId":application,"scopeName":if application == "global" {"global"} else {"x_acme_demo"},"name":"App"},
        "currentUpdateSet":{"sysId":UPDATE,"name":if application == "global" {"Default"} else {"App Default"}}}})
}
async fn base(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/navpage.do"))
        .respond_with(ResponseTemplate::new(200).set_body_string(bootstrap()))
        .mount(server)
        .await;
    Mock::given(method("GET")).and(path("/api/now/ui/user/current_user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"result":{"user_sys_id":USER,"user_name":"admin","user_display_name":"Administrator"}})))
        .mount(server).await;
    Mock::given(method("GET"))
        .and(path(format!("/api/now/table/sys_user/{USER}")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"result":{"sys_domain":{"value":"global"}}})),
        )
        .mount(server)
        .await;
}

#[tokio::test]
async fn form_requests_use_rotated_native_cookies_and_refreshed_csrf() {
    use snow_cli::{
        auth::native_session::NativeSessionAuth,
        client::{BackgroundScriptOptions, SnowClient},
        config::native_session::NativeSession,
        models::secret::Secret,
    };
    let server = MockServer::start().await;
    base(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/now/ui/concoursepicker/current"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pickers("global")))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/sys.scripts.modern.do"))
        .respond_with(ResponseTemplate::new(200).set_body_string("g_ck='form-csrf';"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/sys.scripts.do"))
        .and(header("Cookie", "JSESSIONID=initial-secret; route=node1"))
        .and(header("X-UserToken", "form-csrf"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Set-Cookie", "JSESSIONID=rotated-secret; Path=/"),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/sys.scripts.do"))
        .and(header("Cookie", "route=node1; JSESSIONID=rotated-secret"))
        .and(header("X-UserToken", "form-csrf"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/sys.scripts.do"))
        .and(header("Cookie", "route=node1; JSESSIONID=rotated-secret"))
        .and(header("X-UserToken", "csrf-secret"))
        .and(wiremock::matchers::body_string_contains(
            "sysparm_ck=csrf-secret",
        ))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let auth = NativeSessionAuth::transient(NativeSession {
        instance: server.uri(),
        cookie_header: Secret::new("JSESSIONID=initial-secret; route=node1".into()),
        csrf_token: Secret::new("initial-csrf".into()),
        authenticated_user: None,
    });
    let mut client = SnowClient::new(server.uri(), Box::new(auth)).unwrap();
    assert_eq!(
        client
            .execute_background_script(
                "/sys.scripts.do",
                "gs.info('first')",
                "global",
                BackgroundScriptOptions::default()
            )
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .native_credentials()
            .await
            .unwrap()
            .cookie_header
            .expose_secret(),
        "route=node1; JSESSIONID=rotated-secret"
    );
    assert_eq!(
        client
            .execute_background_script(
                "/sys.scripts.do",
                "gs.info('second')",
                "global",
                BackgroundScriptOptions::default()
            )
            .await
            .unwrap()
            .status(),
        200
    );
    // Native state has no second credential owner in the form-session cache.
    assert!(client.form_session().is_none());
    client.inspect_native_session().await.unwrap();
    assert_eq!(
        client
            .execute_background_script(
                "/sys.scripts.do",
                "gs.info('third')",
                "global",
                BackgroundScriptOptions::default()
            )
            .await
            .unwrap()
            .status(),
        200
    );
}

#[tokio::test]
async fn switch_failures_retain_uncertainty_and_safe_cause() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    for verification_failure in [false, true] {
        let server = MockServer::start().await;
        base(&server).await;
        let switched = Arc::new(AtomicBool::new(false));
        let read = switched.clone();
        Mock::given(method("GET"))
            .and(path("/api/now/ui/concoursepicker/current"))
            .respond_with(move |_: &wiremock::Request| {
                if read.load(Ordering::SeqCst) {
                    ResponseTemplate::new(503)
                } else {
                    ResponseTemplate::new(200).set_body_json(pickers("global"))
                }
            })
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/now/ui/concoursepicker/domain"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"result":{"list":[{"value":APP,"label":"TOP"}]}})),
            )
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/api/now/ui/concoursepicker/domain"))
            .respond_with(move |_: &wiremock::Request| {
                switched.store(true, Ordering::SeqCst);
                ResponseTemplate::new(if verification_failure { 200 } else { 503 })
            })
            .expect(1)
            .mount(&server)
            .await;
        let (_dir, config, store) = config(&server.uri());
        let output = command("full", &config, &store)
            .args(["session", "switch", "domain", APP])
            .assert()
            .code(1)
            .get_output()
            .clone();
        assert!(output.stdout.is_empty());
        let data: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(data["error"]["code"], "SESSION_SWITCH_UNCERTAIN");
        assert_eq!(data["error"]["retry"], "manual_review");
        assert_eq!(data["error"]["status"], 503);
        assert!(
            data["error"]["detail"]
                .as_str()
                .unwrap()
                .contains("SERVER_ERROR")
        );
        let message = data["error"]["message"].as_str().unwrap();
        assert!(message.contains("session show"));
        assert!(message.contains(if verification_failure {
            "verification read-back failed"
        } else {
            "request failed"
        }));
        assert!(
            !String::from_utf8(output.stderr)
                .unwrap()
                .contains("csrf-secret")
        );
    }
}

#[tokio::test]
async fn native_inspection_is_redacted_and_distinguishes_available_elevation() {
    let server = MockServer::start().await;
    base(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/now/ui/concoursepicker/current"))
        .and(header("Cookie", "JSESSIONID=initial-secret; route=node1"))
        .and(header("X-UserToken", "csrf-secret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pickers("global")))
        .expect(1)
        .mount(&server)
        .await;
    let (_dir, config, store) = config(&server.uri());
    let output = command("ro", &config, &store)
        .args(["session", "show"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let data: Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(data["transport"], "native_cookie");
    assert_eq!(data["active_elevated_roles"], json!(["security_admin"]));
    assert_eq!(
        data["available_elevated_roles"],
        json!(["security_admin", "soap"])
    );
    assert_eq!(data["home_domain"], "global");
    assert!(data["record_domain"].is_null());
    let stdout = String::from_utf8(output).unwrap();
    for secret in ["initial-secret", "csrf-secret", "do-not-output"] {
        assert!(!stdout.contains(secret));
    }
}

#[tokio::test]
async fn switch_verifies_all_contexts_and_resolves_scope_name() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/navpage.do"))
        .respond_with(ResponseTemplate::new(200).set_body_string(bootstrap()))
        // Switch should fetch /navpage.do only once instead of 3 times.
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/api/now/ui/user/current_user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"result":{"user_sys_id":USER,"user_name":"admin","user_display_name":"Administrator"}})))
        .mount(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("/api/now/table/sys_user/{USER}")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"result":{"sys_domain":{"value":"global"}}})),
        )
        .mount(&server)
        .await;
    let switched = Arc::new(AtomicBool::new(false));
    let read = switched.clone();
    Mock::given(method("GET"))
        .and(path("/api/now/ui/concoursepicker/current"))
        .respond_with(move |_: &wiremock::Request| {
            ResponseTemplate::new(200).set_body_json(pickers(if read.load(Ordering::SeqCst) {
                APP
            } else {
                "global"
            }))
        })
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/now/ui/concoursepicker/application"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"result":{"list":[{"sysId":APP,"scopeName":"x_acme_demo","name":"App"}]}}),
        ))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/api/now/ui/concoursepicker/application"))
        .and(header("Cookie", "JSESSIONID=initial-secret; route=node1"))
        .and(header("X-UserToken", "csrf-secret"))
        .and(body_json(json!({"app_id":APP})))
        .respond_with(move |_: &wiremock::Request| {
            switched.store(true, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(json!({"result":{}}))
        })
        .expect(1)
        .mount(&server)
        .await;
    let (_dir, config, store) = config(&server.uri());
    command("full", &config, &store)
        .args(["session", "switch", "application", "x_acme_demo"])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"verified\":true"))
        .stdout(predicate::str::contains("App Default"));
}

#[tokio::test]
async fn switch_rejects_incomplete_context_after_mutation() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    for missing in ["currentDomain", "currentApplication", "currentUpdateSet"] {
        let server = MockServer::start().await;
        base(&server).await;
        let switched = Arc::new(AtomicBool::new(false));
        let read = switched.clone();
        Mock::given(method("GET"))
            .and(path("/api/now/ui/concoursepicker/current"))
            .respond_with(move |_: &wiremock::Request| {
                let mut context = pickers(if read.load(Ordering::SeqCst) {
                    APP
                } else {
                    "global"
                });
                if read.load(Ordering::SeqCst) {
                    context["result"].as_object_mut().unwrap().remove(missing);
                }
                ResponseTemplate::new(200).set_body_json(context)
            })
            .expect(2)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/now/ui/concoursepicker/application"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"result":{"list":[{"sysId":APP,"name":"App"}]}})),
            )
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/api/now/ui/concoursepicker/application"))
            .respond_with(move |_: &wiremock::Request| {
                switched.store(true, Ordering::SeqCst);
                ResponseTemplate::new(200).set_body_json(json!({"result":{}}))
            })
            .expect(1)
            .mount(&server)
            .await;
        let (_dir, config, store) = config(&server.uri());
        let result = command("full", &config, &store)
            .args(["session", "switch", "application", APP])
            .assert()
            .code(1)
            .stdout("")
            .stderr(predicate::str::contains("all three picker contexts"));
        assert_uncertain_switch(result.get_output());
    }
}

/// A sent switch that cannot be verified is a known uncertain outcome, never replay-safe.
fn assert_uncertain_switch(output: &std::process::Output) {
    let error: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(error["error"]["code"], "SESSION_SWITCH_UNCERTAIN");
    assert_eq!(error["error"]["class"], "command");
    assert_eq!(error["error"]["retry"], "manual_review");
    assert!(
        error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("session show")
    );
}

#[tokio::test]
async fn successful_http_status_does_not_mean_verified_switch() {
    let server = MockServer::start().await;
    base(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/now/ui/concoursepicker/current"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pickers("global")))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/now/ui/concoursepicker/domain"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"result":{"list":[{"value":APP,"label":"TOP"}]}})),
        )
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/api/now/ui/concoursepicker/domain"))
        .and(body_json(json!({"value":APP})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"result":{}})))
        .expect(1)
        .mount(&server)
        .await;
    let (_dir, config, store) = config(&server.uri());
    let result = command("full", &config, &store)
        .args(["session", "switch", "domain", APP])
        .assert()
        .failure()
        .stderr(predicate::str::contains("SESSION_SWITCH_UNCERTAIN"))
        .stderr(predicate::str::contains("manual_review"))
        .stderr(predicate::str::contains("session show"));
    assert_uncertain_switch(result.get_output());
}

#[tokio::test]
async fn switch_csv_is_rejected_before_any_network_mutation() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let (_dir, config, store) = config(&server.uri());
    command("full", &config, &store)
        .args(["--output", "csv", "session", "switch", "domain", APP])
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("VALIDATION_ERROR"));
}

#[tokio::test]
async fn expiry_does_not_trigger_basic_login_or_mutation() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/navpage.do"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("x-is-logged-in", "false")
                .set_body_string("login form"),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let (_dir, config, store) = config(&server.uri());
    command("full", &config, &store)
        .args(["session", "switch", "domain", "global"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("expired"));
}

#[tokio::test]
async fn rotated_cookies_are_persisted_and_reused_by_table_commands() {
    let server = MockServer::start().await;
    base(&server).await;
    Mock::given(method("GET"))
        .and(path("/navpage.do"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Set-Cookie", "JSESSIONID=rotated-secret; Path=/; HttpOnly")
                .set_body_string(bootstrap()),
        )
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/now/ui/concoursepicker/current"))
        .and(header("Cookie", "route=node1; JSESSIONID=rotated-secret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pickers("global")))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/now/table/incident"))
        .and(header("Cookie", "route=node1; JSESSIONID=rotated-secret"))
        .and(header("X-UserToken", "csrf-secret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"result":[]})))
        .expect(1)
        .mount(&server)
        .await;
    let (_dir, config, store) = config(&server.uri());
    command("ro", &config, &store)
        .args(["session", "show"])
        .assert()
        .success();
    command("ro", &config, &store)
        .args(["table", "list", "incident"])
        .assert()
        .success();
}

#[tokio::test]
async fn expiry_response_persists_cookie_deletion_without_login_fallback() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/navpage.do"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("x-is-logged-in", "false")
                .insert_header(
                    "Set-Cookie",
                    "JSESSIONID=initial-secret; Expires=Thu, 01 Jan 1970 00:00:00 GMT; Path=/",
                )
                .set_body_string("login form"),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let (_dir, config, store) = config(&server.uri());
    command("ro", &config, &store)
        .args(["session", "show"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("expired"));
    let saved: Value = serde_json::from_str(
        &common::read_stored_credential(&config, &store, "native", "native_session").unwrap(),
    )
    .unwrap();
    assert_eq!(saved["cookie_header"], "route=node1");
}

#[tokio::test]
async fn access_denial_preserves_cookie_rotation_for_subsequent_requests() {
    let server = MockServer::start().await;
    base(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/now/table/incident"))
        .and(header("Cookie", "JSESSIONID=initial-secret; route=node1"))
        .respond_with(
            ResponseTemplate::new(403)
                .insert_header("Set-Cookie", "JSESSIONID=rotated-secret; Path=/; HttpOnly")
                .set_body_json(json!({"error":{"message":"Access denied"}})),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/now/ui/concoursepicker/current"))
        .and(header("Cookie", "route=node1; JSESSIONID=rotated-secret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pickers("global")))
        .expect(1)
        .mount(&server)
        .await;
    let (_dir, config, store) = config(&server.uri());
    command("ro", &config, &store)
        .args(["table", "list", "incident"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("Access denied"));
    let saved: Value = serde_json::from_str(
        &common::read_stored_credential(&config, &store, "native", "native_session").unwrap(),
    )
    .unwrap();
    assert_eq!(
        saved["cookie_header"],
        "route=node1; JSESSIONID=rotated-secret"
    );
    command("ro", &config, &store)
        .args(["session", "show"])
        .assert()
        .success();
}

#[tokio::test]
async fn cross_instance_override_is_rejected_before_sending_cookies() {
    let first = MockServer::start().await;
    let second = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&second)
        .await;
    let (_dir, config, store) = config(&first.uri());
    command("full", &config, &store)
        .args(["--instance", &second.uri(), "table", "list", "incident"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("INSTANCE_MISMATCH"));
}

#[tokio::test]
async fn read_only_policy_blocks_switching_before_network() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let (_dir, config, store) = config(&server.uri());
    command("full", &config, &store)
        .args(["--read-only", "session", "switch", "domain", "global"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("POLICY_DENIED"));
    command("ro", &config, &store)
        .args(["session", "switch", "domain", "global"])
        .assert()
        .failure();
}

#[tokio::test]
async fn cookie_attachment_creates_dedicated_profile_without_exporting_secrets() {
    let server = MockServer::start().await;
    base(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/now/ui/concoursepicker/current"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pickers("global")))
        .mount(&server)
        .await;
    let (_dir, config, store) = config(&server.uri());
    command("ro", &config, &store)
        .args([
            "--profile",
            "source",
            "session",
            "attach",
            "attached",
            "--cookie-stdin",
        ])
        .write_stdin("JSESSIONID=attached-secret\n")
        .assert()
        .success()
        .stdout(predicate::str::contains("attached-secret").not())
        .stdout(predicate::str::contains("csrf-secret").not());
    let saved = std::fs::read_to_string(&config).unwrap();
    assert!(saved.contains("native_session"));
    assert!(!saved.contains("attached-secret"));
    let credential =
        common::read_stored_credential(&config, &store, "attached", "native_session").unwrap();
    assert!(credential.contains("attached-secret"));
    command("ro", &config, &store)
        .args(["--profile", "attached", "session", "forget"])
        .assert()
        .success();
    assert!(
        common::read_stored_credential(&config, &store, "attached", "native_session").is_none()
    );
}

#[tokio::test]
async fn already_current_update_set_is_verified_without_a_put() {
    let server = MockServer::start().await;
    base(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/now/ui/concoursepicker/current"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pickers("global")))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/now/ui/concoursepicker/updateset"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"result":{"updateSet":[{"sysId":UPDATE,"name":"Default [Global]"}]}}),
        ))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(400))
        .expect(0)
        .mount(&server)
        .await;
    let (_dir, config, store) = config(&server.uri());
    command("full", &config, &store)
        .args(["session", "switch", "updateset", UPDATE])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"verified\":true"));
}

#[tokio::test]
async fn current_application_id_that_the_picker_names_differently_is_a_no_op() {
    // Live PDIs report Global's current-application sysId as a real sys_id
    // while the application picker lists it as `global`.
    const GLOBAL_APP_ID: &str = "b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1";
    let server = MockServer::start().await;
    base(&server).await;
    let mut current = pickers("global");
    current["result"]["currentApplication"]["sysId"] = json!(GLOBAL_APP_ID);
    Mock::given(method("GET"))
        .and(path("/api/now/ui/concoursepicker/current"))
        .respond_with(ResponseTemplate::new(200).set_body_json(current))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/now/ui/concoursepicker/application"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"result":{"list":[{"sysId":"global","scopeName":"global","name":"Global"}]}}),
        ))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(400))
        .expect(0)
        .mount(&server)
        .await;
    let (_dir, config, store) = config(&server.uri());
    for requested in [GLOBAL_APP_ID, "global"] {
        command("full", &config, &store)
            .args(["session", "switch", "application", requested])
            .assert()
            .success()
            .stdout(predicate::str::contains("\"changed\":false"));
    }
    command("full", &config, &store)
        .args(["session", "switch", "application", "x_missing_app"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("VALIDATION_ERROR"));
}

#[tokio::test]
async fn update_set_switch_uses_native_body_and_verifies_result() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let server = MockServer::start().await;
    base(&server).await;
    let switched = Arc::new(AtomicBool::new(false));
    let read = switched.clone();
    Mock::given(method("GET"))
        .and(path("/api/now/ui/concoursepicker/current"))
        .respond_with(move |_: &wiremock::Request| {
            let mut context = pickers("global");
            if read.load(Ordering::SeqCst) {
                context["result"]["currentUpdateSet"]["sysId"] = json!(APP);
            }
            ResponseTemplate::new(200).set_body_json(context)
        })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/now/ui/concoursepicker/updateset"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!({"result":{"updateSet":[{"sysId":APP,"name":"Work [Global]"}]}}),
            ),
        )
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/api/now/ui/concoursepicker/updateset"))
        .and(body_json(json!({"sysId":APP,"name":"Work [Global]"})))
        .respond_with(move |_: &wiremock::Request| {
            switched.store(true, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(json!({"result":{"success":true}}))
        })
        .expect(1)
        .mount(&server)
        .await;
    let (_dir, config, store) = config(&server.uri());
    command("full", &config, &store)
        .args(["session", "switch", "updateset", APP])
        .assert()
        .success();
}

#[tokio::test]
async fn login_verifies_cookie_only_identity_and_does_not_store_password() {
    let server = MockServer::start().await;
    base(&server).await;
    Mock::given(method("POST"))
        .and(path("/login.do"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("Location", "/navpage.do")
                .insert_header("Set-Cookie", "JSESSIONID=login-secret; Path=/; HttpOnly"),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/now/ui/user/current_user"))
        .and(header("Cookie", "JSESSIONID=login-secret"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"result":{"user_sys_id":USER,"user_name":"admin"}})),
        )
        .with_priority(1)
        .expect(1)
        .mount(&server)
        .await;
    let (_dir, config, store) = config(&server.uri());
    command("full", &config, &store)
        .args([
            "--profile",
            "source",
            "session",
            "login",
            "loggedin",
            "--password-stdin",
        ])
        .write_stdin("password-secret\n")
        .assert()
        .success()
        .stdout(predicate::str::contains("login-secret").not())
        .stdout(predicate::str::contains("password-secret").not());
    let saved =
        common::read_stored_credential(&config, &store, "loggedin", "native_session").unwrap();
    assert!(saved.contains("login-secret"));
    assert!(!saved.contains("password-secret"));
    let requests = server.received_requests().await.unwrap();
    assert!(
        requests
            .iter()
            .filter(|r| r.method == "GET")
            .all(|r| !r.headers.contains_key("authorization"))
    );
    command("full", &config, &store)
        .args(["--profile", "loggedin", "auth", "token"])
        .assert()
        .failure()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("not exported"));
}

#[tokio::test]
async fn native_bootstrap_follows_same_origin_shell_redirect_with_rotated_cookies() {
    let server = MockServer::start().await;
    base(&server).await;
    Mock::given(method("GET"))
        .and(path("/navpage.do"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("Location", "/now/nav/ui/home")
                .insert_header("Set-Cookie", "route=node2; Path=/"),
        )
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/now/nav/ui/home"))
        .and(header("Cookie", "JSESSIONID=initial-secret; route=node2"))
        .respond_with(ResponseTemplate::new(200).set_body_string(bootstrap()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/now/ui/concoursepicker/current"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pickers("global")))
        .mount(&server)
        .await;
    let (_dir, config, store) = config(&server.uri());
    command("ro", &config, &store)
        .args(["session", "show"])
        .assert()
        .success();
}

#[tokio::test]
async fn native_bootstrap_rejects_cross_origin_redirect_before_network() {
    let server = MockServer::start().await;
    let other = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/navpage.do"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("Location", format!("{}/home", other.uri())),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&other)
        .await;
    let (_dir, config, store) = config(&server.uri());
    command("ro", &config, &store)
        .args(["session", "show"])
        .assert()
        .failure();
}

#[tokio::test]
async fn bootstrap_http_errors_preserve_status_class_and_retry() {
    for (status, code, exit, retry) in [
        (403, "FORBIDDEN", 5, "never"),
        (404, "NOT_FOUND", 4, "never"),
        (503, "SERVER_ERROR", 5, "safe_reads_only"),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/navpage.do"))
            .respond_with(ResponseTemplate::new(status).set_body_string("private bootstrap body"))
            .expect(1)
            .mount(&server)
            .await;
        let (_dir, config, store) = config(&server.uri());
        let result = command("ro", &config, &store)
            .args(["session", "show"])
            .assert()
            .code(exit)
            .stdout("");
        let error: Value = serde_json::from_slice(&result.get_output().stderr).unwrap();
        assert_eq!(error["error"]["code"], code);
        assert_eq!(error["error"]["status"], status);
        assert_eq!(error["error"]["class"], "api");
        assert_eq!(error["error"]["retry"], retry);
        assert!(
            !String::from_utf8_lossy(&result.get_output().stderr)
                .contains("private bootstrap body")
        );
    }
}

#[tokio::test]
async fn incomplete_context_blocks_even_already_current_switch_before_put() {
    for invalid in [Value::Null, json!({"sysId":42}), json!({"sysId":""})] {
        let server = MockServer::start().await;
        base(&server).await;
        let mut context = pickers("global");
        context["result"]["currentUpdateSet"] = invalid;
        Mock::given(method("GET"))
            .and(path("/api/now/ui/concoursepicker/current"))
            .respond_with(ResponseTemplate::new(200).set_body_json(context))
            .mount(&server)
            .await;
        let (_dir, config, store) = config(&server.uri());
        let rejected = command("full", &config, &store)
            .args(["session", "switch", "domain", "global"])
            .assert()
            .code(2)
            .stdout("")
            .stderr(predicate::str::contains("No mutation was attempted"));
        let error: Value = serde_json::from_slice(&rejected.get_output().stderr).unwrap();
        assert_eq!(error["error"]["code"], "VALIDATION_ERROR");
        assert_eq!(error["error"]["class"], "validation");
        assert_eq!(error["error"]["retry"], "never");
        assert!(
            server
                .received_requests()
                .await
                .unwrap()
                .iter()
                .all(|request| request.method != "PUT")
        );
        // Inspection remains available with explicit unknown metadata.
        let result = command("ro", &config, &store)
            .args(["session", "show"])
            .assert()
            .success();
        let inspection: Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
        assert!(inspection["update_set"].is_null());
        assert!(
            inspection["unavailable"]
                .as_array()
                .unwrap()
                .contains(&json!("update_set"))
        );
    }
}

#[tokio::test]
async fn session_input_rejections_are_validation_errors_before_network() {
    let server = MockServer::start().await;
    let (_dir, config, store) = config(&server.uri());
    for (args, stdin) in [
        (
            vec![
                "--profile",
                "source",
                "session",
                "attach",
                "bad/name",
                "--cookie-stdin",
            ],
            "cookie",
        ),
        (
            vec![
                "--profile",
                "source",
                "session",
                "attach",
                "source",
                "--cookie-stdin",
            ],
            "cookie",
        ),
        (
            vec![
                "--profile",
                "source",
                "session",
                "attach",
                "new",
                "--cookie-stdin",
            ],
            "",
        ),
        (
            vec![
                "--profile",
                "source",
                "session",
                "attach",
                "new",
                "--cookie-stdin",
            ],
            "cookie\nsecond-line",
        ),
        (vec!["--profile", "source", "session", "show"], ""),
        (
            vec![
                "--profile",
                "native",
                "session",
                "login",
                "new",
                "--password-stdin",
            ],
            "secret",
        ),
    ] {
        let result = command("full", &config, &store)
            .args(args)
            .write_stdin(stdin)
            .assert()
            .code(2)
            .stdout("");
        let error: Value = serde_json::from_slice(&result.get_output().stderr).unwrap();
        assert_eq!(error["error"]["code"], "VALIDATION_ERROR");
        assert_eq!(error["error"]["class"], "validation");
        assert_eq!(error["error"]["retry"], "never");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn switch_read_back_preserves_http_and_timeout_causes() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    for timeout in [false, true] {
        let server = MockServer::start().await;
        base(&server).await;
        let switched = Arc::new(AtomicBool::new(false));
        let read = switched.clone();
        Mock::given(method("GET"))
            .and(path("/api/now/ui/concoursepicker/current"))
            .respond_with(move |_: &wiremock::Request| {
                if read.load(Ordering::SeqCst) {
                    if timeout {
                        ResponseTemplate::new(200).set_delay(std::time::Duration::from_secs(2))
                    } else {
                        ResponseTemplate::new(403)
                    }
                } else {
                    ResponseTemplate::new(200).set_body_json(pickers("global"))
                }
            })
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/now/ui/concoursepicker/application"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"result":{"list":[{"sysId":APP,"name":"App"}]}})),
            )
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/api/now/ui/concoursepicker/application"))
            .respond_with(move |_: &wiremock::Request| {
                switched.store(true, Ordering::SeqCst);
                ResponseTemplate::new(200).set_body_json(json!({"result":{}}))
            })
            .expect(1)
            .mount(&server)
            .await;
        let (_dir, config, store) = config(&server.uri());
        let result = command("full", &config, &store)
            .args([
                "--timeout-secs",
                "1",
                "session",
                "switch",
                "application",
                APP,
            ])
            .assert()
            .code(1)
            .stdout("");
        let error: Value = serde_json::from_slice(&result.get_output().stderr).unwrap();
        assert_eq!(error["error"]["code"], "SESSION_SWITCH_UNCERTAIN");
        // The PUT was already sent, so a transient cause must not read as replay-safe.
        assert_eq!(error["error"]["retry"], "manual_review");
        let detail = error["error"]["detail"].as_str().unwrap();
        let cause = if timeout {
            "REQUEST_TIMEOUT"
        } else {
            "FORBIDDEN"
        };
        assert!(detail.contains(cause), "{detail}");
    }
}

#[tokio::test]
async fn unknown_source_profile_is_config_error_before_network() {
    let server = MockServer::start().await;
    let (_dir, config, store) = config(&server.uri());
    for args in [
        vec!["--profile", "missing", "session", "login", "fresh"],
        vec![
            "--profile",
            "missing",
            "session",
            "attach",
            "fresh",
            "--cookie-stdin",
        ],
    ] {
        let result = command("full", &config, &store)
            .args(args)
            .write_stdin("secret")
            .assert()
            .code(2)
            .stdout("");
        let error: Value = serde_json::from_slice(&result.get_output().stderr).unwrap();
        assert_eq!(error["error"]["code"], "PROFILE_NOT_FOUND");
        assert_eq!(error["error"]["class"], "config");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}
