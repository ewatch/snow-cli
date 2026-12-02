use std::time::Duration;

use super::*;

/// Maximum time `snu check-connection --verify` waits for the SN-Utils browser
/// helper tab to reconnect when the command encounters broker startup (capped
/// by `--timeout-secs`). An already-running broker skips this grace window.
pub(super) const COLD_START_VERIFY_CONNECT_GRACE_SECS: u64 = 5;
const COLD_START_STATUS_POLL_INTERVAL: Duration = Duration::from_millis(100);

pub(super) async fn connect_bridge(
    timeout_secs: u64,
    banner: Option<&str>,
) -> anyhow::Result<BrokerBridge> {
    let bridge = BrokerBridge::connect_or_spawn().await?;
    tracing::debug!("SN-Utils broker connected");

    if let Some(message) = banner {
        let _ = bridge.send_banner(message, timeout_secs).await;
    }

    Ok(bridge)
}

pub(super) async fn connect_and_wait_for_session(
    timeout_secs: u64,
    target_origin: Option<String>,
) -> anyhow::Result<(BrokerBridge, SnuInstance)> {
    let bridge = connect_bridge(
        timeout_secs,
        Some("snow-cli SN-Utils bridge connected. Run /token in a ServiceNow tab if the helper has not sent the browser session yet."),
    )
    .await?;
    let instance = bridge
        .wait_for_session(timeout_secs, false, target_origin)
        .await?;
    Ok((bridge, instance))
}

pub(super) async fn connect_and_wait_for_fresh_session(
    timeout_secs: u64,
    target_origin: Option<String>,
) -> anyhow::Result<(BrokerBridge, SnuInstance)> {
    let bridge = connect_bridge(
        timeout_secs,
        Some("snow-cli SN-Utils bridge connected. Run /token in a ServiceNow tab to refresh the browser session metadata."),
    )
    .await?;
    let instance = bridge
        .wait_for_session(timeout_secs, true, target_origin)
        .await?;
    Ok((bridge, instance))
}

const SNU_NOT_CONNECTED_MESSAGE: &str = "SN-Utils browser helper tab is not connected. Open the SN-Utils ScriptSync helper tab in your browser and run /token in a ServiceNow tab.";
const SNU_STALE_TOKEN_MESSAGE: &str =
    "ServiceNow rejected the cached session token. Run /token in a ServiceNow tab to refresh it.";

/// Report bridge/browser connectivity without hanging on the legacy
/// `{"command":"check_connection"}` payload, which the current SN-Utils
/// ScriptSync helper never answers. Instead we (1) ensure the broker is running
/// and inspect its live status, (2) only probe the helper tab and refresh
/// capabilities when a helper tab is actually connected (avoiding a 20s wait
/// when disconnected), and (3) fold in the broker's session bookkeeping.
///
/// With `--verify`, the JSON snapshot is still printed to stdout, and the
/// command exits non-zero if the helper tab is disconnected or session
/// verification fails (matching `auth status --verify`). When `--verify`
/// encounters broker startup (including racing another caller that started the
/// broker), wait up to 5s (capped by `timeout_secs`) for the browser helper tab
/// to reconnect before concluding it is disconnected.
pub(super) async fn handle_check_connection(
    timeout_secs: u64,
    verify: bool,
    target_origin: Option<String>,
    output_format: &OutputFormat,
) -> anyhow::Result<()> {
    let bridge = BrokerBridge::connect_or_spawn().await?;
    let connect_grace = cold_start_verify_grace(timeout_secs, verify, bridge.encountered_startup());
    let initial_status = wait_for_browser_status(
        || bridge.status(),
        connect_grace,
        COLD_START_STATUS_POLL_INTERVAL,
    )
    .await?;

    let (browser_responsive, verification, capability_error, status) =
        if initial_status.browser_connected {
            let banner_ok = bridge
                .send_banner(
                    "snow-cli check-connection: SN-Utils bridge is responsive.",
                    timeout_secs,
                )
                .await
                .is_ok();
            // `--verify` proves (or disproves) the cached g_ck against ServiceNow with a
            // cheap probe query. Verification failure is recorded in the snapshot first so
            // the full diagnostic payload always arrives on stdout before returning Err.
            let verification = if verify {
                Some(
                    bridge
                        .verify_session(timeout_secs, target_origin.clone())
                        .await,
                )
            } else {
                None
            };
            let capability_error = bridge
                .refresh_helper_capabilities(timeout_secs)
                .await
                .err()
                .map(|error| error.to_string());
            let refreshed_status = bridge.status().await?;
            (
                refreshed_status.browser_connected && banner_ok,
                verification,
                capability_error,
                refreshed_status,
            )
        } else {
            let verification = verify.then(|| Err(anyhow!(SNU_NOT_CONNECTED_MESSAGE)));
            (false, verification, None, initial_status)
        };

    let selected_origin = target_origin.or_else(|| {
        status
            .latest_instance_url
            .as_deref()
            .and_then(crate::snu::protocol::normalize_origin)
    });
    let verify_failure = if verify {
        check_connection_verify_error(&status, verification.as_ref())
    } else {
        None
    };
    let mut result = build_check_connection_result(&status, browser_responsive, verification);
    if let Some(object) = result.as_object_mut() {
        if let Some(origin) = selected_origin {
            object.insert(
                "selected_instance_origin".to_string(),
                Value::String(origin.clone()),
            );
            object.insert(
                "selected_instance_security_gates".to_string(),
                status
                    .helper
                    .instance_gates
                    .get(&origin)
                    .map_or(Value::Null, |snapshot| json!(snapshot)),
            );
        }
        if let Some(error) = capability_error {
            object.insert(
                "helper_capabilities_error".to_string(),
                Value::String(error),
            );
        }
    }
    print_output(&result, output_format)?;
    if let Some(error) = verify_failure {
        return Err(error.into());
    }
    Ok(())
}

pub(super) fn cold_start_verify_grace(
    timeout_secs: u64,
    verify: bool,
    encountered_startup: bool,
) -> Duration {
    if verify && encountered_startup {
        Duration::from_secs(timeout_secs.min(COLD_START_VERIFY_CONNECT_GRACE_SECS))
    } else {
        Duration::ZERO
    }
}

pub(super) async fn wait_for_browser_status<F, Fut>(
    mut fetch_status: F,
    max_wait: Duration,
    poll_interval: Duration,
) -> anyhow::Result<BrokerStatus>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<BrokerStatus>>,
{
    let mut status = fetch_status().await?;
    if status.browser_connected || max_wait.is_zero() {
        return Ok(status);
    }

    let Some(deadline) = tokio::time::Instant::now().checked_add(max_wait) else {
        return Ok(status);
    };
    let step_cap = poll_interval.max(Duration::from_millis(1));
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return Ok(status);
        }
        let step = (deadline - now).min(step_cap);
        tokio::time::sleep(step).await;
        status = fetch_status().await?;
        if status.browser_connected {
            return Ok(status);
        }
    }
}

pub(super) fn check_connection_verify_error(
    status: &BrokerStatus,
    verification: Option<&anyhow::Result<bool>>,
) -> Option<crate::snu::broker::BrokerClientError> {
    if !status.browser_connected {
        return Some(crate::snu::broker::BrokerClientError {
            code: "SNU_NOT_CONNECTED".to_string(),
            message: SNU_NOT_CONNECTED_MESSAGE.to_string(),
        });
    }
    match verification {
        Some(Ok(true)) => None,
        Some(Ok(false)) => Some(crate::snu::broker::BrokerClientError {
            code: "SNU_VERIFY_FAILED".to_string(),
            message: SNU_STALE_TOKEN_MESSAGE.to_string(),
        }),
        Some(Err(error)) => Some(crate::snu::broker::BrokerClientError {
            code: "SNU_VERIFY_FAILED".to_string(),
            message: error.to_string(),
        }),
        None => Some(crate::snu::broker::BrokerClientError {
            code: "SNU_VERIFY_FAILED".to_string(),
            message: "SN-Utils session verification did not complete.".to_string(),
        }),
    }
}

/// Report instance metadata from the broker's session state (URL, origin,
/// captured `g_ck` presence, and scope) instead of the legacy
/// `{"command":"get_instance_info"}` payload the current helper never answers.
/// `connect_or_spawn` restarts the broker (reloading any persisted sessions) if
/// it is not already running.
pub(super) async fn handle_get_instance_info(
    target_origin: Option<String>,
    output_format: &OutputFormat,
) -> anyhow::Result<()> {
    let bridge = BrokerBridge::connect_or_spawn().await?;
    let status = bridge.status().await?;
    let value = build_instance_info_result(&status, target_origin.as_deref())?;
    print_output(&value, output_format)
}

pub(super) fn build_check_connection_result(
    status: &BrokerStatus,
    browser_responsive: bool,
    verification: Option<anyhow::Result<bool>>,
) -> Value {
    let mut result = json!({
        "connected": status.browser_connected && browser_responsive,
        "broker_running": true,
        "broker_version": status.version,
        "ipc_addr": status.ipc_addr,
        "browser_connected": status.browser_connected,
        "helper": status.helper,
        "session_count": status.session_count,
        "latest_instance_url": status.latest_instance_url,
        "instances": status.instances,
    });
    if let (Some(verification), Some(object)) = (verification, result.as_object_mut()) {
        match verification {
            Ok(valid) => {
                object.insert("token_valid".to_string(), Value::Bool(valid));
                if !valid {
                    object.insert(
                        "hint".to_string(),
                        Value::String(SNU_STALE_TOKEN_MESSAGE.to_string()),
                    );
                }
            }
            Err(error) => {
                object.insert("token_valid".to_string(), Value::Null);
                object.insert("verify_error".to_string(), Value::String(error.to_string()));
            }
        }
    }
    result
}

pub(super) fn build_instance_info_result(
    status: &BrokerStatus,
    target_origin: Option<&str>,
) -> anyhow::Result<Value> {
    let instance = match target_origin {
        Some(origin) => status
            .instances
            .iter()
            .find(|instance| instance.origin == origin)
            .ok_or_else(|| {
                anyhow!(
                    "no SN-Utils browser session for {origin}. Run /token in a ServiceNow tab for that instance first."
                )
            })?,
        None => status
            .instances
            .iter()
            .find(|instance| instance.is_latest)
            .or_else(|| status.instances.first())
            .ok_or_else(|| {
                anyhow!("no SN-Utils browser session yet. Run /token in a ServiceNow tab first.")
            })?,
    };
    Ok(json!({
        "url": instance.url,
        "origin": instance.origin,
        "has_g_ck": instance.has_g_ck,
        "scope": instance.scope,
        "is_latest": instance.is_latest,
        "browser_connected": status.browser_connected,
        "captured_at": instance.captured_at,
        "last_verified_at": instance.last_verified_at,
    }))
}
