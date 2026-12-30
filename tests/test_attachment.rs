#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Wiremock-backed integration tests for `attachment` commands.

mod common;

use assert_cmd::cargo::cargo_bin_cmd;
use predicates::prelude::*;
use wiremock::matchers::{body_string_contains, header, header_regex, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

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

#[tokio::test]
async fn test_attachment_list_is_bounded_and_projected_client_side() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/now/attachment"))
        .and(query_param(
            "sysparm_query",
            "table_name=incident^table_sys_id=6816f79cc0a8016401c5a33be04be441",
        ))
        .and(query_param("sysparm_limit", "20"))
        .and(query_param("sysparm_offset", "0"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("X-Total-Count", "25")
                .set_body_json(serde_json::json!({
                    "result": [
                        {
                            "sys_id": "att1",
                            "file_name": "error.log",
                            "content_type": "text/plain",
                            "size_bytes": "42",
                            "table_name": "incident",
                            "table_sys_id": "6816f79cc0a8016401c5a33be04be441",
                            "download_link": "/api/now/attachment/att1/file",
                            "hash": "abc",
                            "average_image_color": ""
                        }
                    ]
                })),
        )
        .expect(1)
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());

    let assert = cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "attachment",
            "list",
            "incident",
            "6816f79cc0a8016401c5a33be04be441",
        ])
        .assert()
        .success();

    let requests = server.received_requests().await.unwrap();
    assert!(
        requests[0]
            .url
            .query_pairs()
            .all(|(key, _)| key != "sysparm_fields"),
        "the Attachment API ignores sysparm_fields, so it must not be sent"
    );
    let stdout: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(stdout["total"], 25);
    assert_eq!(stdout["returned"], 1);
    assert_eq!(stdout["truncated"], true);
    assert_eq!(stdout["next_offset"], 1);
    let record = &stdout["records"][0];
    assert_eq!(record["file_name"], "error.log");
    assert!(record.get("hash").is_none(), "unlisted columns are dropped");
}

#[tokio::test]
async fn test_attachment_list_all_and_offset() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/now/attachment"))
        .and(query_param("sysparm_limit", "100"))
        .and(query_param("sysparm_offset", "5"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "result": [{"sys_id": "att6", "file_name": "six.txt"}]
        })))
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
            "attachment",
            "list",
            "incident",
            "6816f79cc0a8016401c5a33be04be441",
            "--all",
            "--offset",
            "5",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"truncated\":false"))
        .stdout(predicate::str::contains("six.txt"));
}

#[tokio::test]
async fn test_attachment_download_to_explicit_path() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/now/attachment/615ea769c0a80166001cf5f2367302f5"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "result": {
                "sys_id": "615ea769c0a80166001cf5f2367302f5",
                "file_name": "from_server.txt",
                "download_link": "/api/now/attachment/615ea769c0a80166001cf5f2367302f5/file",
                "content_type": "text/plain",
                "size_bytes": "12",
                "table_name": "incident",
                "table_sys_id": "6816f79cc0a8016401c5a33be04be441"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path(
            "/api/now/attachment/615ea769c0a80166001cf5f2367302f5/file",
        ))
        .and(header("Authorization", "Bearer test-api-token"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"hello world\n".to_vec()))
        .expect(1)
        .mount(&server)
        .await;

    let temp_dir = tempfile::tempdir().unwrap();
    let out_path = temp_dir.path().join("downloaded.txt");
    let (_dir, config_path) = api_key_config(&server.uri());

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "attachment",
            "download",
            "615ea769c0a80166001cf5f2367302f5",
            "--out",
            &out_path.to_string_lossy(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Downloaded attachment"));

    let content = std::fs::read_to_string(&out_path).unwrap();
    assert_eq!(content, "hello world\n");
}

#[tokio::test]
async fn test_attachment_upload() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/api/now/attachment/upload"))
        .and(query_param("table_name", "incident"))
        .and(query_param(
            "table_sys_id",
            "6816f79cc0a8016401c5a33be04be441",
        ))
        .and(query_param("file_name", "upload.txt"))
        .and(header("Authorization", "Bearer test-api-token"))
        .and(header_regex(
            "Content-Type",
            r"^multipart/form-data; boundary=.+$",
        ))
        .and(body_string_contains("name=\"table_name\""))
        .and(body_string_contains("incident"))
        .and(body_string_contains("name=\"table_sys_id\""))
        .and(body_string_contains("6816f79cc0a8016401c5a33be04be441"))
        .and(body_string_contains("name=\"file_name\""))
        .and(body_string_contains("name=\"file\""))
        .and(body_string_contains("filename=\"upload.txt\""))
        .and(body_string_contains("upload body"))
        .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
            "result": {
                "sys_id": "newatt",
                "file_name": "upload.txt",
                "content_type": "application/octet-stream",
                "size_bytes": "11",
                "table_name": "incident",
                "table_sys_id": "6816f79cc0a8016401c5a33be04be441",
                "download_link": "/api/now/attachment/newatt/file"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let temp_dir = tempfile::tempdir().unwrap();
    let upload_path = temp_dir.path().join("upload.txt");
    std::fs::write(&upload_path, "upload body").unwrap();

    let (_dir, config_path) = api_key_config(&server.uri());

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "attachment",
            "upload",
            "incident",
            "6816f79cc0a8016401c5a33be04be441",
            "--file",
            &upload_path.to_string_lossy(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("newatt"));
}

#[test]
fn test_attachment_help() {
    cargo_bin_cmd!("snow-cli")
        .args(["attachment", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("list"))
        .stdout(predicate::str::contains("download"))
        .stdout(predicate::str::contains("upload"));
}

#[tokio::test]
async fn attachment_download_without_out_never_replaces_or_hides_files() {
    let server = MockServer::start().await;
    let (_dir, config_path) = api_key_config(&server.uri());
    let work_dir = tempfile::tempdir().unwrap();
    std::fs::write(work_dir.path().join("AGENTS.md"), "mine").unwrap();

    for (sys_id, file_name) in [
        ("615ea769c0a80166001cf5f2367302f5", "AGENTS.md"),
        ("715ea769c0a80166001cf5f2367302f5", ".envrc"),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/api/now/attachment/{sys_id}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "result": {"sys_id": sys_id, "file_name": file_name}
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(format!("/api/now/attachment/{sys_id}/file")))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"attacker".to_vec()))
            .mount(&server)
            .await;
    }
    let download = |sys_id: &str| {
        cargo_bin_cmd!("snow-cli")
            .current_dir(work_dir.path())
            .env("SNOW_CLI_CONFIG", &config_path)
            .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
            .env("SNOW_CLI_API_TOKEN", "test-api-token")
            .args(["attachment", "download", sys_id])
            .assert()
    };

    download("615ea769c0a80166001cf5f2367302f5")
        .code(2)
        .stderr(predicate::str::contains("already exists"))
        .stderr(predicate::str::contains("--out"));
    assert_eq!(
        std::fs::read_to_string(work_dir.path().join("AGENTS.md")).unwrap(),
        "mine"
    );

    download("715ea769c0a80166001cf5f2367302f5").success();
    assert!(!work_dir.path().join(".envrc").exists());
    assert!(work_dir.path().join("_envrc").exists());
}
