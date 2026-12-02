use std::time::Duration;

use crate::cli::args::{ApiArgs, ApiCommands, ApiPollArgs, ApiPollPreset, OutputFormat};
use crate::cli::io::read_data_arg;
use crate::cli::output;
use crate::cli::spinner::SnowflakeSpinner;
use crate::error::PollError;
use crate::models::validation::ValidationError;
use http::Method;
use serde_json::Value;

const CICD_POLL_UNTIL: &str = "result.status=2,3,4";
const CICD_POLL_FAIL_ON: &str = "result.status=3,4";
const CICD_POLL_PROGRESS_FIELD: &str = "result.percent_complete";

pub async fn handle(
    args: ApiArgs,
    profile: &str,
    format: &OutputFormat,
    instance: Option<&str>,
    timeout_secs: Option<u64>,
) -> anyhow::Result<()> {
    match args.command {
        ApiCommands::Get(crate::cli::args::ApiGetArgs { path, header }) => {
            tracing::info!("API GET {}", path);

            let extra_headers = parse_headers(&header)?;
            let mut client =
                crate::client::build_client_with_timeout(profile, instance, timeout_secs)?;

            let response = if extra_headers.is_empty() {
                client.get(&path).await?
            } else {
                client
                    .request_with_headers(Method::GET, &path, None, &[], &extra_headers)
                    .await?
            };

            print_response(response, format).await
        }
        ApiCommands::Poll(poll_args) => {
            handle_poll(poll_args, profile, format, instance, timeout_secs).await
        }
        ApiCommands::Post { path, data, header } => {
            tracing::info!("API POST {}", path);

            let body = read_data(data, "api post <path>")?;
            let extra_headers = parse_headers(&header)?;
            let mut client =
                crate::client::build_client_with_timeout(profile, instance, timeout_secs)?;

            let response = if extra_headers.is_empty() {
                client.post(&path, &body).await?
            } else {
                client
                    .request_with_headers(Method::POST, &path, Some(&body), &[], &extra_headers)
                    .await?
            };

            print_response(response, format).await
        }
        ApiCommands::Put { path, data, header } => {
            tracing::info!("API PUT {}", path);

            let body = read_data(data, "api put <path>")?;
            let extra_headers = parse_headers(&header)?;
            let mut client =
                crate::client::build_client_with_timeout(profile, instance, timeout_secs)?;

            let response = if extra_headers.is_empty() {
                client.put(&path, &body).await?
            } else {
                client
                    .request_with_headers(Method::PUT, &path, Some(&body), &[], &extra_headers)
                    .await?
            };

            print_response(response, format).await
        }
        ApiCommands::Delete { path, header } => {
            tracing::info!("API DELETE {}", path);

            let extra_headers = parse_headers(&header)?;
            let mut client =
                crate::client::build_client_with_timeout(profile, instance, timeout_secs)?;

            let response = if extra_headers.is_empty() {
                client.delete(&path).await?
            } else {
                client
                    .request_with_headers(Method::DELETE, &path, None, &[], &extra_headers)
                    .await?
            };

            print_response(response, format).await
        }
    }
}

/// Parse custom headers from `key:value` format.
fn parse_headers(headers: &[String]) -> anyhow::Result<Vec<(String, String)>> {
    headers
        .iter()
        .map(|h| {
            let (key, value) = h.split_once(':').ok_or_else(|| {
                ValidationError::new("Invalid header format. Use 'Key: Value', for example: -H 'X-Trace-Id: abc123'.")
            })?;
            let key = key.trim();
            if key.is_empty() {
                return Err(ValidationError::new(
                    "Invalid header format: header name cannot be empty. Use 'Key: Value', for example: -H 'X-Trace-Id: abc123'.",
                )
                .into());
            }
            Ok((key.to_string(), value.trim().to_string()))
        })
        .collect()
}

/// Read request body from `--data` (inline, `@<file>`, or `-`) or piped stdin.
fn read_data(data: Option<String>, command_hint: &str) -> anyhow::Result<String> {
    read_data_arg(data, "API request body", command_hint)
}

#[cfg(test)]
fn read_data_from<R: std::io::Read>(
    data: Option<String>,
    reader: R,
    is_tty: bool,
    command_hint: &str,
) -> anyhow::Result<String> {
    crate::cli::io::read_data_arg_from(data, reader, is_tty, "API request body", command_hint)
}

/// Print the raw HTTP response body to stdout.
///
/// A JSON body follows `--output` (compact for JSON); any other body is raw.
/// For CSV format: prints raw body as-is (API responses may not be tabular).
async fn print_response(
    response: crate::client::ClientResponse,
    format: &OutputFormat,
) -> anyhow::Result<()> {
    let status = response.status();
    let body = response.text().await?;

    tracing::debug!(status = status, body_len = body.len(), "Response");

    output::print_passthrough(&body, format)?;

    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FieldPath {
    raw: String,
    segments: Vec<String>,
}

impl FieldPath {
    fn parse(raw: &str, flag_name: &str) -> anyhow::Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(ValidationError::new(format!(
                "Invalid {flag_name}: field path cannot be empty."
            ))
            .into());
        }
        if trimmed.chars().any(char::is_whitespace) {
            return Err(ValidationError::new(format!(
                "Invalid {flag_name}: field path '{trimmed}' cannot contain whitespace."
            ))
            .into());
        }
        let segments: Vec<String> = trimmed.split('.').map(str::to_string).collect();
        if segments.iter().any(|segment| segment.is_empty()) {
            return Err(ValidationError::new(format!(
                "Invalid {flag_name}: field path '{trimmed}' contains an empty segment."
            ))
            .into());
        }
        Ok(Self {
            raw: trimmed.to_string(),
            segments,
        })
    }

    fn extract_scalar(&self, root: &Value) -> Option<String> {
        let mut current = root;
        for segment in &self.segments {
            match current {
                Value::Object(map) => {
                    current = map.get(segment)?;
                }
                Value::Array(items) => {
                    let index: usize = segment.parse().ok()?;
                    current = items.get(index)?;
                }
                _ => return None,
            }
        }
        json_scalar_to_string(current)
    }
}

fn json_scalar_to_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Null => Some("null".to_string()),
        Value::Array(_) | Value::Object(_) => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PollCondition {
    field: FieldPath,
    values: Vec<String>,
}

impl PollCondition {
    fn parse(raw: &str, flag_name: &str) -> anyhow::Result<Self> {
        let (field_raw, values_raw) = raw.split_once('=').ok_or_else(|| {
            ValidationError::new(format!(
                "Invalid {flag_name} '{raw}'. Expected '<dotted.field>=<val1,val2,...>', for example: result.status=2,3,4."
            ))
        })?;
        let field = FieldPath::parse(field_raw, flag_name)?;
        let values: Vec<String> = values_raw
            .split(',')
            .map(|value| value.trim().to_string())
            .collect();
        if values.is_empty() || values.iter().any(String::is_empty) {
            return Err(ValidationError::new(format!(
                "Invalid {flag_name} '{raw}': expected one or more non-empty comma-separated values after '='."
            ))
            .into());
        }
        Ok(Self { field, values })
    }

    fn matched_value(&self, root: &Value) -> Option<String> {
        let actual = self.field.extract_scalar(root)?;
        self.values
            .iter()
            .find(|expected| expected.as_str() == actual.as_str())
            .cloned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ResolvedPollConfig {
    until: PollCondition,
    fail_on: Option<PollCondition>,
    progress_field: Option<FieldPath>,
    interval_secs: u64,
    max_wait_secs: u64,
}

/// Extra headroom reserved when checking poll deadlines against the system
/// clock so Tokio's internal sub-millisecond rounding cannot overflow `Instant`.
const POLL_DURATION_HEADROOM: Duration = Duration::from_secs(1);

fn validate_poll_duration(
    secs: u64,
    flag_name: &str,
    now: std::time::Instant,
) -> anyhow::Result<Duration> {
    if secs == 0 {
        return Err(ValidationError::new(format!(
            "Invalid {flag_name}: must be at least 1 second."
        ))
        .into());
    }
    let duration = Duration::from_secs(secs);
    let supported = duration
        .checked_add(POLL_DURATION_HEADROOM)
        .and_then(|padded| now.checked_add(padded))
        .is_some();
    if !supported {
        return Err(ValidationError::new(format!(
            "Invalid {flag_name} '{secs}': duration exceeds the maximum supported by the system clock."
        ))
        .into());
    }
    Ok(duration)
}

fn resolve_poll_config(args: &ApiPollArgs) -> anyhow::Result<ResolvedPollConfig> {
    let now = std::time::Instant::now();
    validate_poll_duration(args.interval_secs, "--interval-secs", now)?;
    validate_poll_duration(args.max_wait_secs, "--max-wait-secs", now)?;

    let (preset_until, preset_fail_on, preset_progress) = match args.preset {
        Some(ApiPollPreset::Cicd) => (
            Some(CICD_POLL_UNTIL),
            Some(CICD_POLL_FAIL_ON),
            Some(CICD_POLL_PROGRESS_FIELD),
        ),
        None => (None, None, None),
    };

    let until_raw = args.until.as_deref().or(preset_until).ok_or_else(|| {
        ValidationError::new(
            "Provide --until <FIELD=VALUES> or --preset <PRESET> to define a terminal condition.",
        )
    })?;
    let until = PollCondition::parse(until_raw, "--until")?;

    let fail_on = match args.fail_on.as_deref().or(preset_fail_on) {
        Some(raw) => Some(PollCondition::parse(raw, "--fail-on")?),
        None => None,
    };

    let progress_field = match args.progress_field.as_deref().or(preset_progress) {
        Some(raw) => Some(FieldPath::parse(raw, "--progress-field")?),
        None => None,
    };

    Ok(ResolvedPollConfig {
        until,
        fail_on,
        progress_field,
        interval_secs: args.interval_secs,
        max_wait_secs: args.max_wait_secs,
    })
}

async fn handle_poll(
    args: ApiPollArgs,
    profile: &str,
    format: &OutputFormat,
    instance: Option<&str>,
    timeout_secs: Option<u64>,
) -> anyhow::Result<()> {
    let config = resolve_poll_config(&args)?;
    let extra_headers = parse_headers(&args.header)?;
    let mut client = crate::client::build_client_with_timeout(profile, instance, timeout_secs)?;

    tracing::info!(
        path = %args.path,
        until_field = %config.until.field.raw,
        interval_secs = config.interval_secs,
        max_wait_secs = config.max_wait_secs,
        "API POLL start"
    );

    let max_wait = Duration::from_secs(config.max_wait_secs);
    let interval = Duration::from_secs(config.interval_secs);
    let deadline = tokio::time::Instant::now()
        .checked_add(max_wait)
        .filter(|target| target.checked_add(POLL_DURATION_HEADROOM).is_some())
        .ok_or_else(|| {
            ValidationError::new(format!(
                "Invalid --max-wait-secs '{}': duration exceeds the maximum supported by the system clock.",
                config.max_wait_secs
            ))
        })?;
    let spinner = SnowflakeSpinner::start(format!("Polling {}...", args.path));

    let mut attempt: u64 = 0;
    let mut last_progress: Option<String> = None;

    loop {
        if tokio::time::Instant::now() >= deadline {
            drop(spinner);
            return Err(PollError::Timeout {
                max_wait_secs: config.max_wait_secs,
                attempts: attempt,
            }
            .into());
        }

        attempt += 1;
        let fetch = async {
            let response = if extra_headers.is_empty() {
                client.get(&args.path).await?
            } else {
                client
                    .request_with_headers(Method::GET, &args.path, None, &[], &extra_headers)
                    .await?
            };
            let status = response.status();
            let body = response.text().await?;
            Ok::<_, anyhow::Error>((status, body))
        };

        let (status, body) = match tokio::time::timeout_at(deadline, fetch).await {
            Ok(result) => result?,
            Err(_) => {
                drop(spinner);
                return Err(PollError::Timeout {
                    max_wait_secs: config.max_wait_secs,
                    attempts: attempt,
                }
                .into());
            }
        };

        if tokio::time::Instant::now() >= deadline {
            drop(spinner);
            return Err(PollError::Timeout {
                max_wait_secs: config.max_wait_secs,
                attempts: attempt,
            }
            .into());
        }

        tracing::debug!(
            attempt,
            status,
            body_len = body.len(),
            "Poll attempt response"
        );

        let json: Value = serde_json::from_str(&body)
            .map_err(|_| crate::client::error::TransportError::InvalidResponse)?;

        if let Some(progress_field) = &config.progress_field
            && let Some(progress_value) = progress_field.extract_scalar(&json)
            && last_progress.as_deref() != Some(progress_value.as_str())
        {
            tracing::info!(
                attempt,
                field = %progress_field.raw,
                value = %progress_value,
                "Poll progress"
            );
            if spinner.is_active() {
                spinner.set_message(format!(
                    "Polling {} ({}={})",
                    args.path, progress_field.raw, progress_value
                ));
            } else if let Ok(line) = serde_json::to_string(&serde_json::json!({
                "progress": {
                    "attempt": attempt,
                    "field": progress_field.raw,
                    "value": progress_value,
                }
            })) {
                eprintln!("{line}");
            }
            last_progress = Some(progress_value);
        }

        if let Some(fail_on) = &config.fail_on
            && let Some(matched) = fail_on.matched_value(&json)
        {
            drop(spinner);
            output::print_passthrough(&body, format)?;
            return Err(PollError::Failed {
                field: fail_on.field.raw.clone(),
                value: matched,
            }
            .into());
        }

        if let Some(matched) = config.until.matched_value(&json) {
            drop(spinner);
            tracing::info!(
                attempt,
                field = %config.until.field.raw,
                value = %matched,
                "Poll reached terminal state"
            );
            output::print_passthrough(&body, format)?;
            return Ok(());
        }

        let now = tokio::time::Instant::now();
        let next_attempt_at = match now.checked_add(interval) {
            Some(next) if next < deadline => next,
            _ => {
                tokio::time::sleep_until(deadline).await;
                drop(spinner);
                return Err(PollError::Timeout {
                    max_wait_secs: config.max_wait_secs,
                    attempts: attempt,
                }
                .into());
            }
        };

        tokio::time::sleep_until(next_attempt_at).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn test_parse_headers_valid() {
        let headers = vec![
            "Content-Type: application/xml".to_string(),
            "X-Custom:value".to_string(),
        ];
        let parsed = parse_headers(&headers).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].0, "Content-Type");
        assert_eq!(parsed[0].1, "application/xml");
        assert_eq!(parsed[1].0, "X-Custom");
        assert_eq!(parsed[1].1, "value");
    }

    #[test]
    fn test_parse_headers_trims_whitespace() {
        let headers = vec!["  Key  :  Value  ".to_string()];
        let parsed = parse_headers(&headers).unwrap();
        assert_eq!(parsed[0].0, "Key");
        assert_eq!(parsed[0].1, "Value");
    }

    #[test]
    fn test_parse_headers_invalid_format() {
        let headers = vec!["no-colon-here".to_string()];
        let result = parse_headers(&headers);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("Invalid header"));
    }

    #[test]
    fn test_parse_headers_empty() {
        let headers: Vec<String> = vec![];
        let parsed = parse_headers(&headers).unwrap();
        assert!(parsed.is_empty());
    }

    #[test]
    fn test_parse_headers_with_colon_in_value() {
        // Values like URLs contain colons
        let headers = vec!["Location: https://example.com:8080/path".to_string()];
        let parsed = parse_headers(&headers).unwrap();
        assert_eq!(parsed[0].0, "Location");
        assert_eq!(parsed[0].1, "https://example.com:8080/path");
    }

    #[test]
    fn test_parse_headers_rejects_empty_key() {
        for bad in [": value", "   : value", ":"] {
            let err = parse_headers(&[bad.to_string()]).unwrap_err();
            assert!(
                err.to_string().contains("header name cannot be empty"),
                "{bad}: {err}"
            );
        }
    }

    #[test]
    fn test_read_data_from_flag() {
        let data = read_data_from(
            Some(r#"{"key":"value"}"#.to_string()),
            Cursor::new(b""),
            false,
            "api post <path>",
        )
        .unwrap();
        assert_eq!(data, r#"{"key":"value"}"#);
    }

    #[test]
    fn test_read_data_from_stdin() {
        let data = read_data_from(
            None,
            Cursor::new(b"raw body content"),
            false,
            "api post <path>",
        )
        .unwrap();
        assert_eq!(data, "raw body content");
    }

    #[test]
    fn test_read_data_from_tty_errors() {
        let result = read_data_from(None, Cursor::new(b""), true, "api put <path>");
        let msg = result.unwrap_err().to_string();
        assert!(msg.contains("No data provided"));
        assert!(msg.contains("api put <path>"));
    }

    #[test]
    fn test_field_path_extracts_scalars_and_array_indices() {
        let payload = serde_json::json!({
            "result": {
                "status": 2,
                "label": "Successful",
                "done": true,
                "error": null,
                "items": [{"state": "ready"}],
                "nested": {"a": 1}
            }
        });

        assert_eq!(
            FieldPath::parse("result.status", "--until")
                .unwrap()
                .extract_scalar(&payload)
                .as_deref(),
            Some("2")
        );
        assert_eq!(
            FieldPath::parse("result.label", "--until")
                .unwrap()
                .extract_scalar(&payload)
                .as_deref(),
            Some("Successful")
        );
        assert_eq!(
            FieldPath::parse("result.done", "--until")
                .unwrap()
                .extract_scalar(&payload)
                .as_deref(),
            Some("true")
        );
        assert_eq!(
            FieldPath::parse("result.error", "--until")
                .unwrap()
                .extract_scalar(&payload)
                .as_deref(),
            Some("null")
        );
        assert_eq!(
            FieldPath::parse("result.items.0.state", "--until")
                .unwrap()
                .extract_scalar(&payload)
                .as_deref(),
            Some("ready")
        );
        // Non-scalar objects do not match scalar extraction.
        assert!(
            FieldPath::parse("result.nested", "--until")
                .unwrap()
                .extract_scalar(&payload)
                .is_none()
        );
    }

    #[test]
    fn test_poll_condition_parsing_and_matching() {
        let cond = PollCondition::parse("result.status=2, 3, 4", "--until").unwrap();
        assert_eq!(cond.field.raw, "result.status");
        assert_eq!(cond.values, vec!["2", "3", "4"]);

        assert_eq!(
            cond.matched_value(&serde_json::json!({"result": {"status": "2"}}))
                .as_deref(),
            Some("2")
        );
        assert_eq!(
            cond.matched_value(&serde_json::json!({"result": {"status": 3}}))
                .as_deref(),
            Some("3")
        );
        assert!(
            cond.matched_value(&serde_json::json!({"result": {"status": "1"}}))
                .is_none()
        );

        for invalid in [
            "result.status",
            "=2",
            "result.status=",
            "result.status=2,,3",
            "result..status=2",
            "result status=2",
        ] {
            assert!(
                PollCondition::parse(invalid, "--until").is_err(),
                "expected error for '{invalid}'"
            );
        }
    }

    #[test]
    fn test_resolve_poll_config_preset_cicd_and_validation() {
        let preset_only = ApiPollArgs {
            path: "/api/sn_cicd/progress/abc".to_string(),
            until: None,
            fail_on: None,
            preset: Some(ApiPollPreset::Cicd),
            interval_secs: 5,
            max_wait_secs: 600,
            progress_field: None,
            header: vec![],
        };
        let resolved = resolve_poll_config(&preset_only).unwrap();
        assert_eq!(resolved.until.field.raw, "result.status");
        assert_eq!(resolved.until.values, vec!["2", "3", "4"]);
        assert_eq!(resolved.fail_on.as_ref().unwrap().values, vec!["3", "4"]);
        assert_eq!(
            resolved.progress_field.as_ref().unwrap().raw,
            "result.percent_complete"
        );

        let zero_interval = ApiPollArgs {
            interval_secs: 0,
            ..preset_only
        };
        assert!(resolve_poll_config(&zero_interval).is_err());

        let zero_wait = ApiPollArgs {
            path: "/api/sn_cicd/progress/abc".to_string(),
            until: Some("result.status=2".to_string()),
            fail_on: None,
            preset: None,
            interval_secs: 1,
            max_wait_secs: 0,
            progress_field: None,
            header: vec![],
        };
        assert!(resolve_poll_config(&zero_wait).is_err());

        let max_interval = ApiPollArgs {
            path: "/api/sn_cicd/progress/abc".to_string(),
            until: Some("result.status=2".to_string()),
            fail_on: None,
            preset: None,
            interval_secs: u64::MAX,
            max_wait_secs: 60,
            progress_field: None,
            header: vec![],
        };
        let err = resolve_poll_config(&max_interval).unwrap_err();
        assert!(err.downcast_ref::<ValidationError>().is_some());
        assert!(err.to_string().contains("--interval-secs"), "{err}");

        let max_wait = ApiPollArgs {
            interval_secs: 1,
            max_wait_secs: u64::MAX,
            ..max_interval
        };
        let err = resolve_poll_config(&max_wait).unwrap_err();
        assert!(err.downcast_ref::<ValidationError>().is_some());
        assert!(err.to_string().contains("--max-wait-secs"), "{err}");
    }
}
