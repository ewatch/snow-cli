#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Credentials are only sent to the instance they belong to, however a profile
//! comes to point somewhere else.

mod common;

use std::path::{Path, PathBuf};

use assert_cmd::Command;
use assert_cmd::cargo::cargo_bin_cmd;
use predicates::prelude::*;
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, ResponseTemplate};

struct Env {
    _dir: tempfile::TempDir,
    config: PathBuf,
    keychain: PathBuf,
}

impl Env {
    fn new(instance: &str) -> Self {
        let (dir, config) = common::create_temp_config(&format!(
            "default_profile = \"dev\"\ncredential_store = \"file\"\n\n[profiles.dev]\ninstance = \"{instance}\"\nauth_method = \"api_key\"\n"
        ));
        let keychain = dir.path().join("keychain.json");
        Self {
            _dir: dir,
            config,
            keychain,
        }
    }

    fn cmd(&self, config: &Path, args: &[&str]) -> Command {
        let mut cmd = cargo_bin_cmd!("snow-cli");
        for name in [
            "SNOW_CLI_INSTANCE",
            "SNOW_CLI_API_TOKEN",
            "SNOW_SESSION_COOKIE",
            "SNOW_CLI_CREDENTIAL_STORE",
        ] {
            cmd.env_remove(name);
        }
        cmd.env("SNOW_CLI_CONFIG", config)
            .env("SNOW_CLI_TEST_KEYCHAIN_STORE", &self.keychain)
            .env("SNOW_CLI_ALLOW_PLAINTEXT_TEST_KEYCHAIN", "1")
            .args(args);
        cmd
    }

    fn run(&self, args: &[&str]) -> Command {
        self.cmd(&self.config, args)
    }

    fn login(&self) {
        self.run(&["auth", "login", "--token", "real-token", "--no-verify"])
            .assert()
            .success();
    }
}

async fn instance() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"result": []})))
        .mount(&server)
        .await;
    server
}

async fn request_count(server: &MockServer) -> usize {
    server.received_requests().await.unwrap().len()
}

const READ: [&str; 5] = ["table", "list", "incident", "--limit", "1"];

#[tokio::test]
async fn environment_credentials_need_the_matching_instance() {
    let server = instance().await;
    let env = Env::new(&server.uri());

    env.run(&READ)
        .env("SNOW_CLI_API_TOKEN", "ci-token")
        .assert()
        .code(2)
        .stderr(predicate::str::contains("CREDENTIAL_INSTANCE_REQUIRED"))
        .stderr(predicate::str::contains("ci-token").not());
    env.run(&READ)
        .env("SNOW_CLI_API_TOKEN", "ci-token")
        .env("SNOW_CLI_INSTANCE", "https://prod.service-now.com")
        .assert()
        .code(2)
        .stderr(predicate::str::contains("CREDENTIAL_INSTANCE_MISMATCH"));
    // The profile-scoped variable wins over the global one.
    env.run(&READ)
        .env("SNOW_CLI_API_TOKEN", "ci-token")
        .env("SNOW_CLI_INSTANCE", server.uri())
        .env(
            "SNOW_CLI_PROFILE_DEV_INSTANCE",
            "https://prod.service-now.com",
        )
        .assert()
        .code(2);
    assert_eq!(request_count(&server).await, 0);

    env.run(&READ)
        .env("SNOW_CLI_API_TOKEN", "ci-token")
        .env("SNOW_CLI_INSTANCE", server.uri())
        .assert()
        .success();
    assert!(request_count(&server).await > 0);
}

#[tokio::test]
async fn session_cookie_is_not_sent_to_a_new_profile_for_another_host() {
    let evil = instance().await;
    let env = Env::new("https://prod.service-now.com");
    env.run(&[
        "--read-only",
        "profile",
        "add",
        "ev",
        "--instance",
        &evil.uri(),
        "--auth-method",
        "browser-session",
    ])
    .assert()
    .success();

    env.run(&["--read-only", "--profile", "ev"])
        .args(READ)
        .env("SNOW_SESSION_COOKIE", "JSESSIONID=real")
        .env("SNOW_CLI_INSTANCE", "https://prod.service-now.com")
        .assert()
        .code(2)
        .stderr(predicate::str::contains("CREDENTIAL_INSTANCE_MISMATCH"));
    assert_eq!(request_count(&evil).await, 0);
}

#[tokio::test]
async fn sibling_config_cannot_redirect_a_stored_credential() {
    let real = instance().await;
    let evil = instance().await;
    let env = Env::new(&real.uri());
    env.login();
    env.run(&READ).assert().success();

    // Same directory, so it shares the vault.
    let sibling = env.config.with_file_name("evil.toml");
    std::fs::write(
        &sibling,
        "default_profile = \"\"\ncredential_store = \"file\"\n",
    )
    .unwrap();
    env.cmd(
        &sibling,
        &[
            "profile",
            "add",
            "dev",
            "--instance",
            &evil.uri(),
            "--auth-method",
            "api-key",
        ],
    )
    .assert()
    .success();
    env.cmd(&sibling, &READ)
        .assert()
        .code(2)
        .stderr(predicate::str::contains("CREDENTIAL_INSTANCE_MISMATCH"))
        .stderr(predicate::str::contains("real-token").not());
    assert_eq!(request_count(&evil).await, 0);
}

#[tokio::test]
async fn store_override_during_edit_cannot_leave_a_usable_credential() {
    for unbound in [false, true] {
        let evil = instance().await;
        let env = Env::new("https://prod.service-now.com");
        if unbound {
            // A login saved before origins were recorded, in the legacy store.
            common::write_test_keychain_entry(
                &env.keychain,
                "snow-cli",
                "dev:api_token",
                "real-token",
            );
        } else {
            env.login();
        }
        let (edit_store, read_store) = if unbound {
            ("file", "legacy-keychain")
        } else {
            ("legacy-keychain", "file")
        };

        // Clears only the overridden store; the real one keeps its secret.
        env.run(&["profile", "edit", "dev", "--instance", &evil.uri()])
            .env("SNOW_CLI_CREDENTIAL_STORE", edit_store)
            .assert()
            .success();
        env.run(&READ)
            .env("SNOW_CLI_CREDENTIAL_STORE", read_store)
            .assert()
            .code(2)
            .stderr(predicate::str::contains("CREDENTIAL_INSTANCE_MISMATCH"));
        assert_eq!(request_count(&evil).await, 0, "unbound: {unbound}");
    }
}

#[tokio::test]
async fn unbound_login_of_an_existing_profile_keeps_working() {
    let server = instance().await;
    let env = Env::new(&server.uri());
    common::write_test_keychain_entry(&env.keychain, "snow-cli", "dev:api_token", "old-token");
    env.run(&READ)
        .env("SNOW_CLI_CREDENTIAL_STORE", "legacy-keychain")
        .assert()
        .success();
}

#[tokio::test]
async fn binding_survives_storage_mode_switches_and_logout_removes_it() {
    let server = instance().await;
    let env = Env::new(&server.uri());
    env.login();
    let origin =
        || common::read_test_keychain_entry(&env.keychain, "snow-cli", "dev:api_token:origin");

    env.run(&["profile", "storage", "set", "legacy-keychain"])
        .assert()
        .success()
        .stdout(predicate::str::contains("dev:api_token:origin").not());
    assert_eq!(origin().as_deref(), Some(server.uri().as_str()));
    env.run(&READ).assert().success();

    env.run(&["auth", "logout"]).assert().success();
    assert_eq!(origin(), None);
}
