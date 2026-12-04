use std::collections::HashMap;
use std::fmt::Write as FmtWrite;
use std::io::IsTerminal;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::time::{Duration, timeout};

use crate::auth::Authenticator;
use crate::auth::oauth2::{
    OAuth2Auth, SDK_OAUTH_CLIENT_ID, SDK_OAUTH_REDIRECT_URI, StoredOAuthToken, authorization_url,
    exchange_authorization_code, oauth_redirect_host, oauth_redirect_path, oauth_redirect_port,
    oauth_scope, pkce_code_challenge_s256, sdk_oauth_scope, validate_oauth_redirect_host,
};
use crate::cli::args::{AuthArgs, AuthCommands, OutputFormat};
use crate::cli::output;
use crate::config::credentials;
use crate::config::now_sdk;
use crate::config::profile::{AppConfig, AuthMethod, OAuthGrantType, Profile};

const OAUTH_LOGIN_TIMEOUT: Duration = Duration::from_secs(300);

pub async fn handle(
    args: AuthArgs,
    profile_name: &str,
    format: &OutputFormat,
    instance: Option<&str>,
    timeout_secs: Option<u64>,
) -> anyhow::Result<()> {
    match args.command {
        AuthCommands::Login {
            base:
                crate::cli::args::AuthLoginBaseArgs {
                    password,
                    password_stdin,
                    token,
                    token_stdin,
                    client_secret,
                    client_secret_stdin,
                    session_cookie,
                    session_cookie_stdin,
                    no_browser,
                    sdk_oauth,
                    code_stdin,
                    no_verify,
                },
            also_now_sdk,
            now_sdk_alias,
            set_now_sdk_default,
        } => {
            let callback = if sdk_oauth {
                AuthorizationCodeCallback::SdkManualCode { code_stdin }
            } else {
                AuthorizationCodeCallback::Loopback
            };
            let output = LoginOutput {
                format,
                instance,
                timeout_secs,
                verify: !no_verify,
            };
            handle_login(
                profile_name,
                password,
                password_stdin,
                token,
                token_stdin,
                client_secret,
                client_secret_stdin,
                session_cookie,
                session_cookie_stdin,
                no_browser,
                callback,
                also_now_sdk,
                now_sdk_alias,
                set_now_sdk_default,
                &output,
            )
            .await
        }
        AuthCommands::Logout => handle_logout(profile_name, format).await,
        AuthCommands::Status(crate::cli::args::AuthStatusArgs { verify }) => {
            handle_status(profile_name, format, instance, timeout_secs, verify).await
        }
        AuthCommands::Token { reveal } => handle_token(profile_name, reveal).await,
    }
}

/// `auth login` — Store credentials for the active profile.
///
/// Credentials are read from flags (--password, --token, --client-secret)
/// or prompted interactively when stdin is a TTY. The credential type is
/// determined by the profile's auth_method.
///
/// For OAuth2 password grant, both `--client-secret` and `--password` are required
/// (two separate keychain entries).
///
/// Authorization-code profiles receive the code through `callback`; other auth
/// methods reject [`AuthorizationCodeCallback::SdkManualCode`].
///
/// Stored secrets and authorization-code tokens are verified with one identity
/// request unless `--no-verify` is given; see [`report_stored_login`]. Failed
/// authorization-code logins carry a hint for the step that failed; see
/// [`explain_code_exchange_failure`] and [`explain_oauth_verification_failure`].
#[allow(clippy::too_many_arguments)]
async fn handle_login(
    profile_name: &str,
    password: Option<String>,
    password_stdin: bool,
    token: Option<String>,
    token_stdin: bool,
    client_secret: Option<String>,
    client_secret_stdin: bool,
    session_cookie: Option<String>,
    session_cookie_stdin: bool,
    no_browser: bool,
    callback: AuthorizationCodeCallback,
    also_now_sdk: bool,
    now_sdk_alias: Option<String>,
    set_now_sdk_default: bool,
    output: &LoginOutput<'_>,
) -> anyhow::Result<()> {
    let config = AppConfig::load()?;
    let profile = config
        .active_profile(Some(profile_name))
        .ok_or_else(|| anyhow::anyhow!("{}", config.profile_not_found_message(profile_name)))?;

    if set_now_sdk_default && !also_now_sdk {
        anyhow::bail!("`--set-now-sdk-default` requires `--also-now-sdk`.");
    }

    if also_now_sdk && profile.auth_method != crate::config::profile::AuthMethod::Basic {
        anyhow::bail!(
            "`--also-now-sdk` is only supported for basic auth profiles in this release."
        );
    }

    if matches!(callback, AuthorizationCodeCallback::SdkManualCode { .. })
        && !uses_authorization_code_grant(profile)
    {
        anyhow::bail!(
            "`--sdk-oauth` requires an OAuth2 profile with the authorization-code grant. \
             Use: snow-cli profile edit {} --auth-method oauth2 --oauth-grant-type authorization-code",
            profile_name
        );
    }

    let is_tty = std::io::stdin().is_terminal();

    match &profile.auth_method {
        AuthMethod::Basic => {
            let pw = resolve_secret(password, password_stdin, "Password: ", is_tty, || {
                "Password required for basic auth. Use: snow-cli auth login --password <password>"
                    .to_string()
            })?;
            store_basic_login(
                profile_name,
                profile.instance.as_str(),
                profile.username.as_deref(),
                &pw,
                also_now_sdk,
                now_sdk_alias.as_deref(),
                set_now_sdk_default,
            )?;

            let mut result = serde_json::json!({
                "profile": profile_name,
                "auth_method": profile.auth_method,
                "credential_type": "password",
            });
            if also_now_sdk {
                let alias_name = now_sdk_alias.unwrap_or_else(|| profile_name.to_string());
                result["now_sdk"] = serde_json::json!({
                    "alias": alias_name,
                    "set_default": set_now_sdk_default,
                });
            }
            report_stored_login(profile_name, result, output).await?;
        }
        AuthMethod::ApiKey => {
            let tok = resolve_secret(token, token_stdin, "API token: ", is_tty, || {
                "API token required. Use: snow-cli auth login --token <token>".to_string()
            })?;
            credentials::store_credential(profile_name, "api_token", &tok)?;

            let result = serde_json::json!({
                "profile": profile_name,
                "auth_method": profile.auth_method,
                "credential_type": "api_token",
            });
            report_stored_login(profile_name, result, output).await?;
        }
        AuthMethod::Oauth2 => {
            let grant_type = profile
                .oauth_grant_type
                .clone()
                .unwrap_or(OAuthGrantType::ClientCredentials);

            if grant_type == OAuthGrantType::AuthorizationCode {
                // Resolve the code source first so a missing input fails before any
                // keychain change.
                let manual_code = match callback {
                    AuthorizationCodeCallback::Loopback => None,
                    AuthorizationCodeCallback::SdkManualCode { code_stdin } => {
                        Some(manual_code_source(code_stdin, is_tty)?)
                    }
                };
                let secret = resolve_optional_secret(client_secret, client_secret_stdin)?;
                let app = if manual_code.is_some() {
                    CodeLoginApp::ServiceNowSdk
                } else {
                    CodeLoginApp::ProfileClient
                };

                let (oauth_token, redirect_uri) = match manual_code {
                    None => {
                        run_oauth_authorization_code_login(
                            profile_name,
                            profile,
                            secret.as_deref(),
                            no_browser,
                        )
                        .await
                    }
                    Some(source) => run_oauth_sdk_manual_code_login(
                        profile,
                        secret.as_deref(),
                        no_browser,
                        || read_manual_authorization_code(source),
                    )
                    .await
                    .map(|token| (token, SDK_OAUTH_REDIRECT_URI.to_string())),
                }
                .map_err(|error| explain_code_exchange_failure(error, profile_name, app))?;
                credentials::store_credential(
                    profile_name,
                    "oauth_token",
                    &serde_json::to_string(&oauth_token)?,
                )?;
                // Defer mutating or deleting client_secret until the token exchange
                // succeeds so a failed/cancelled login never destroys working secrets.
                if let Some(secret) = secret.as_deref() {
                    credentials::store_credential(profile_name, "client_secret", secret)?;
                } else {
                    // Public PKCE clients should not accidentally reuse a stale secret from an
                    // earlier confidential-client login for the same profile.
                    credentials::delete_credential(profile_name, "client_secret")?;
                }

                // The exchange proves the user signed in, not that the instance
                // lets this user call the REST API: a missing role only shows up
                // on the first request, so make that request now.
                let result = serde_json::json!({
                    "profile": profile_name,
                    "auth_method": profile.auth_method,
                    "oauth_grant_type": grant_type,
                    "credential_types": credentials::credential_types_for_profile(profile),
                    "redirect_uri": redirect_uri,
                    "scope": oauth_token.scope.or_else(|| profile.oauth_scope.clone()),
                    "has_refresh_token": oauth_token.refresh_token.is_some(),
                });
                report_stored_login(profile_name, result, output)
                    .await
                    .map_err(|error| {
                        explain_oauth_verification_failure(error, profile_name, app)
                    })?;
            } else {
                let secret = resolve_secret(
                    client_secret,
                    client_secret_stdin,
                    "Client secret: ",
                    is_tty,
                    || {
                        "Client secret required for OAuth2. Use: snow-cli auth login --client-secret <secret>"
                        .to_string()
                    },
                )?;
                credentials::store_credential(profile_name, "client_secret", &secret)?;

                // For password grant, also store the user's password
                if grant_type == OAuthGrantType::Password {
                    let pw =
                        resolve_secret(password, password_stdin, "Password: ", is_tty, || {
                            "Password required for OAuth2 password grant. \
                         Use: snow-cli auth login --client-secret <secret> --password <password>"
                                .to_string()
                        })?;
                    credentials::store_credential(profile_name, "password", &pw)?;
                }

                // Only the secret is stored here; verification fetches a token with it.
                let result = serde_json::json!({
                    "profile": profile_name,
                    "auth_method": profile.auth_method,
                    "oauth_grant_type": grant_type,
                    "credential_types": if grant_type == OAuthGrantType::Password {
                        vec!["client_secret", "password"]
                    } else {
                        vec!["client_secret"]
                    },
                });
                report_stored_login(profile_name, result, output).await?;
            }
        }
        AuthMethod::BrowserSession => {
            let cookie = resolve_browser_session_cookie(
                profile_name,
                session_cookie,
                session_cookie_stdin,
                is_tty,
            )
            .await?;

            // Browser session tokens are intentionally NOT stored in the keychain.
            // The caller must export the cookie as SNOW_SESSION_COOKIE for future requests.
            let export_hint = format!("export SNOW_SESSION_COOKIE='{cookie}'");

            let result = serde_json::json!({
                "status": "ready",
                "profile": profile_name,
                "auth_method": profile.auth_method,
                "credential_type": "session_cookie",
                "stored": false,
                "export_hint": export_hint,
                "note": "Browser session tokens are not stored. Set SNOW_SESSION_COOKIE in your environment for future requests.",
            });
            output::print_output(&result, output.format)?;
        }
        AuthMethod::NativeSession => {
            anyhow::bail!(
                "Use session login with a Basic source profile or session attach --cookie-stdin to renew native session credentials."
            );
        }
        other => {
            anyhow::bail!("Auth method {:?} does not support `auth login`.", other);
        }
    }

    tracing::info!("Credentials stored for profile '{}'", profile_name);

    Ok(())
}

async fn resolve_browser_session_cookie(
    profile_name: &str,
    flag_value: Option<String>,
    stdin_flag: bool,
    is_tty: bool,
) -> anyhow::Result<String> {
    if let Some(value) = flag_value {
        return validate_session_cookie(value);
    }
    if stdin_flag {
        return validate_session_cookie(read_secret_from_stdin("session cookie")?);
    }

    if is_tty {
        eprintln!(
            "Paste the full Cookie header from your authenticated ServiceNow browser session."
        );
        eprintln!("Open browser dev tools → Network → any request → Request Headers → Cookie");
        let value = rpassword::prompt_password("Session cookie: ")?;
        return validate_session_cookie(value);
    }

    anyhow::bail!(
        "Session cookie required for browser-session auth in non-interactive mode. \
         Use: snow-cli auth login --profile {} --session-cookie 'JSESSIONID=...; glide_user_route=...'",
        profile_name
    );
}

fn validate_session_cookie(value: String) -> anyhow::Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        anyhow::bail!("Empty credential provided. Aborting.");
    }

    if !trimmed.contains("JSESSIONID=") {
        anyhow::bail!(
            "The ServiceNow session cookie must include JSESSIONID=. Provide the full Cookie header value, for example 'JSESSIONID=...; glide_user_route=...'."
        );
    }

    Ok(trimmed.to_string())
}

/// Where an authorization-code login receives the code from ServiceNow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AuthorizationCodeCallback {
    /// A temporary loopback listener on the profile's redirect URI (default).
    Loopback,
    /// The ServiceNow SDK app's `/sdk-oauth.do` page, which displays the code
    /// for the user to paste (`--sdk-oauth`).
    SdkManualCode { code_stdin: bool },
}

/// How the pasted authorization code is read in the SDK manual-code flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ManualCodeSource {
    Stdin,
    Prompt,
}

fn uses_authorization_code_grant(profile: &Profile) -> bool {
    profile.auth_method == AuthMethod::Oauth2
        && profile.oauth_grant_type.as_ref() == Some(&OAuthGrantType::AuthorizationCode)
}

fn manual_code_source(code_stdin: bool, is_tty: bool) -> anyhow::Result<ManualCodeSource> {
    if code_stdin {
        Ok(ManualCodeSource::Stdin)
    } else if is_tty {
        Ok(ManualCodeSource::Prompt)
    } else {
        anyhow::bail!(
            "`--sdk-oauth` needs the authorization code shown by ServiceNow, but stdin is not a terminal. \
             Pipe the code with `--code-stdin`."
        )
    }
}

/// Read the pasted authorization code without echoing it.
fn read_manual_authorization_code(source: ManualCodeSource) -> anyhow::Result<String> {
    let raw = match source {
        ManualCodeSource::Stdin => read_secret_from_stdin("authorization code")?,
        ManualCodeSource::Prompt => rpassword::prompt_password("Authorization code: ")
            .map_err(|error| anyhow::anyhow!("Could not read the authorization code: {error}"))?,
    };
    validate_authorization_code(&raw)
}

fn validate_authorization_code(raw: &str) -> anyhow::Result<String> {
    let code = raw.trim();
    if code.is_empty() {
        anyhow::bail!("Empty authorization code provided. Aborting.");
    }
    Ok(code.to_string())
}

/// Authorization code + PKCE through the ServiceNow SDK OAuth app.
///
/// Unlike [`run_oauth_authorization_code_login`], no listener is bound: after
/// consent the instance shows the code on [`SDK_OAUTH_REDIRECT_URI`] and
/// `read_code` obtains it from the user. The SDK page shows only the code, so
/// the `state` round trip cannot be checked; the PKCE verifier binds the code
/// to this attempt instead.
async fn run_oauth_sdk_manual_code_login(
    profile: &Profile,
    client_secret: Option<&str>,
    no_browser: bool,
    read_code: impl FnOnce() -> anyhow::Result<String>,
) -> anyhow::Result<StoredOAuthToken> {
    let state = generate_oauth_state();
    let code_verifier = generate_pkce_code_verifier();
    let code_challenge = pkce_code_challenge_s256(&code_verifier);
    let auth_url = authorization_url(
        profile,
        SDK_OAUTH_REDIRECT_URI,
        &state,
        &code_challenge,
        Some(sdk_oauth_scope(profile)),
    )?;

    eprintln!("OAuth authorization URL:\n{auth_url}\n");
    eprintln!(
        "After you approve access, ServiceNow displays an authorization code. Paste it to continue."
    );
    eprintln!(
        "If ServiceNow shows an error page instead of a code, your account may lack a role this \
         instance requires, likely `{SDK_OAUTH_LIKELY_MISSING_ROLE}`. Press Ctrl+C and ask a \
         ServiceNow admin to check your roles."
    );
    open_authorization_url(&auth_url, no_browser);

    let code = read_code()?;
    exchange_authorization_code(
        profile,
        &code,
        SDK_OAUTH_REDIRECT_URI,
        client_secret,
        &code_verifier,
    )
    .await
}

fn open_authorization_url(auth_url: &str, no_browser: bool) {
    if !no_browser && let Err(error) = open::that(auth_url) {
        eprintln!(
            "Could not open the authorization URL automatically: {error}. Open the URL above in a browser."
        );
    }
}

async fn run_oauth_authorization_code_login(
    profile_name: &str,
    profile: &Profile,
    client_secret: Option<&str>,
    no_browser: bool,
) -> anyhow::Result<(StoredOAuthToken, String)> {
    let bind_host = oauth_redirect_host(profile);
    validate_oauth_redirect_host(bind_host)?;
    let port = oauth_redirect_port(profile);
    let redirect_path = oauth_redirect_path(profile);
    let listener = TcpListener::bind((bind_host, port)).await.map_err(|error| {
        anyhow::anyhow!(
            "Failed to bind OAuth redirect listener on {}:{}: {}. Configure a different port with `snow-cli profile edit {} --oauth-redirect-port <port>` and ensure the ServiceNow OAuth app redirect URL matches.",
            bind_host,
            port,
            error,
            profile_name,
        )
    })?;
    let actual_port = listener.local_addr()?.port();
    let redirect_uri = format_oauth_redirect_uri(bind_host, actual_port, &redirect_path);
    let state = generate_oauth_state();
    let code_verifier = generate_pkce_code_verifier();
    let code_challenge = pkce_code_challenge_s256(&code_verifier);
    let auth_url = authorization_url(
        profile,
        &redirect_uri,
        &state,
        &code_challenge,
        oauth_scope(profile),
    )?;

    eprintln!("OAuth authorization URL:\n{auth_url}\n");
    eprintln!("Waiting for ServiceNow OAuth redirect on {redirect_uri} ...");
    open_authorization_url(&auth_url, no_browser);

    let code = wait_for_oauth_redirect(listener, &redirect_path, &state).await?;
    let token =
        exchange_authorization_code(profile, &code, &redirect_uri, client_secret, &code_verifier)
            .await?;
    Ok((token, redirect_uri))
}

fn format_oauth_redirect_uri(bind_host: &str, port: u16, path: &str) -> String {
    if bind_host.contains(':') && !(bind_host.starts_with('[') && bind_host.ends_with(']')) {
        format!("http://[{bind_host}]:{port}{path}")
    } else {
        format!("http://{bind_host}:{port}{path}")
    }
}

async fn wait_for_oauth_redirect(
    listener: TcpListener,
    expected_path: &str,
    expected_state: &str,
) -> anyhow::Result<String> {
    wait_for_oauth_redirect_with_timeout(
        listener,
        expected_path,
        expected_state,
        OAUTH_LOGIN_TIMEOUT,
    )
    .await
}

async fn wait_for_oauth_redirect_with_timeout(
    listener: TcpListener,
    expected_path: &str,
    expected_state: &str,
    total_timeout: Duration,
) -> anyhow::Result<String> {
    // Bound each accepted socket's header read so an idle speculative browser
    // pre-connect cannot starve the real OAuth callback until the full login deadline.
    const PER_CONNECTION_READ_TIMEOUT: Duration = Duration::from_secs(10);
    wait_for_oauth_redirect_with_timeouts(
        listener,
        expected_path,
        expected_state,
        total_timeout,
        PER_CONNECTION_READ_TIMEOUT,
    )
    .await
}

async fn wait_for_oauth_redirect_with_timeouts(
    listener: TcpListener,
    expected_path: &str,
    expected_state: &str,
    total_timeout: Duration,
    per_connection_read_timeout: Duration,
) -> anyhow::Result<String> {
    // Bound the local HTTP header block; TCP reads may split even the request line.
    const MAX_CALLBACK_HEADER_BYTES: usize = 8192;
    let deadline = tokio::time::Instant::now() + total_timeout;

    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            anyhow::bail!(
                "Timed out waiting for ServiceNow OAuth redirect after {} seconds.",
                total_timeout.as_secs()
            );
        }

        let (mut stream, _) = timeout(remaining, listener.accept()).await.map_err(|_| {
            anyhow::anyhow!(
                "Timed out waiting for ServiceNow OAuth redirect after {} seconds.",
                total_timeout.as_secs()
            )
        })??;

        let read_remaining = deadline
            .saturating_duration_since(tokio::time::Instant::now())
            .min(per_connection_read_timeout);
        let request = match timeout(read_remaining, async {
            let mut buffer = vec![0_u8; MAX_CALLBACK_HEADER_BYTES];
            let mut used = 0;
            loop {
                let read = stream.read(&mut buffer[used..]).await?;
                if read == 0 {
                    return Ok::<_, anyhow::Error>(None);
                }
                used += read;
                if buffer[..used]
                    .windows(4)
                    .any(|window| window == b"\r\n\r\n")
                {
                    return Ok(Some(String::from_utf8_lossy(&buffer[..used]).into_owned()));
                }
                anyhow::ensure!(
                    used < MAX_CALLBACK_HEADER_BYTES,
                    "OAuth callback HTTP headers exceed the size limit"
                );
            }
        })
        .await
        {
            Ok(Ok(Some(request))) => request,
            Ok(Ok(None)) => {
                // Ignore empty preconnect sockets from browsers and keep waiting.
                tracing::debug!("Ignoring empty connection on OAuth callback listener");
                continue;
            }
            Ok(Err(error)) => {
                let _ = write_oauth_http_response(&mut stream, 400, &format!("{error}")).await;
                continue;
            }
            Err(_) => {
                if deadline
                    .saturating_duration_since(tokio::time::Instant::now())
                    .is_zero()
                {
                    anyhow::bail!(
                        "Timed out waiting for ServiceNow OAuth redirect after {} seconds.",
                        total_timeout.as_secs()
                    );
                }
                tracing::debug!("Ignoring idle preconnect socket on OAuth callback listener");
                continue;
            }
        };

        let first_line = request.lines().next().unwrap_or_default();
        if !callback_request_matches_path(first_line, expected_path) {
            let _ = write_oauth_http_response(
                &mut stream,
                404,
                "Not found. Waiting for the OAuth callback.",
            )
            .await;
            continue;
        }

        match parse_oauth_callback_request_classified(first_line, expected_path, expected_state) {
            Ok(code) => {
                write_oauth_http_response(
                    &mut stream,
                    200,
                    "OAuth login complete. You can close this browser window and return to snow-cli.",
                )
                .await?;
                return Ok(code);
            }
            Err(OAuthCallbackError::InvalidState(message)) => {
                // Reject unauthenticated/forged probes with HTTP 400 and keep
                // waiting so they cannot abort the real browser login flow.
                tracing::debug!(reason = %message, "Ignoring OAuth callback with invalid state");
                let _ = write_oauth_http_response(
                    &mut stream,
                    400,
                    &format!("OAuth login rejected: {message}"),
                )
                .await;
                continue;
            }
            Err(OAuthCallbackError::Fatal(error)) => {
                write_oauth_http_response(
                    &mut stream,
                    400,
                    &format!("OAuth login failed: {error}"),
                )
                .await?;
                return Err(error);
            }
        }
    }
}

fn callback_request_matches_path(request_line: &str, expected_path: &str) -> bool {
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();
    let (path, _) = target.split_once('?').unwrap_or((target, ""));
    method == "GET" && path == expected_path
}

async fn write_oauth_http_response(
    stream: &mut tokio::net::TcpStream,
    status: u16,
    message: &str,
) -> anyhow::Result<()> {
    let status_text = match status {
        200 => "OK",
        404 => "Not Found",
        _ => "Bad Request",
    };
    let heading = match status {
        200 => "Login complete",
        404 => "Not found",
        _ => "Login failed",
    };
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>snow-cli OAuth</title></head><body><h1>{}</h1><p>{}</p></body></html>",
        heading,
        html_escape(message),
    );
    let response = format!(
        "HTTP/1.1 {status} {status_text}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len(),
    );
    stream.write_all(response.as_bytes()).await?;
    stream.shutdown().await?;
    Ok(())
}

enum OAuthCallbackError {
    InvalidState(String),
    Fatal(anyhow::Error),
}

fn parse_oauth_callback_request_classified(
    request_line: &str,
    expected_path: &str,
    expected_state: &str,
) -> Result<String, OAuthCallbackError> {
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();

    if method != "GET" || target.is_empty() {
        return Err(OAuthCallbackError::InvalidState(
            "Expected an HTTP GET OAuth callback request.".to_string(),
        ));
    }

    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != expected_path {
        return Err(OAuthCallbackError::InvalidState(format!(
            "Unexpected OAuth callback path '{path}', expected '{expected_path}'."
        )));
    }

    let params = parse_query_params(query)
        .map_err(|error| OAuthCallbackError::InvalidState(error.to_string()))?;
    // Always validate state before acting on error or code parameters so
    // an unauthenticated local probe cannot abort login with a forged error.
    let state = params.get("state").ok_or_else(|| {
        OAuthCallbackError::InvalidState(
            "OAuth callback did not include a state parameter.".to_string(),
        )
    })?;
    if state != expected_state {
        return Err(OAuthCallbackError::InvalidState(
            "OAuth callback state did not match the login request.".to_string(),
        ));
    }

    if let Some(error) = params.get("error") {
        let description = params
            .get("error_description")
            .map(String::as_str)
            .unwrap_or("");
        return Err(OAuthCallbackError::Fatal(anyhow::anyhow!(
            "ServiceNow returned OAuth error '{error}': {description}"
        )));
    }

    params.get("code").cloned().ok_or_else(|| {
        OAuthCallbackError::Fatal(anyhow::anyhow!(
            "OAuth callback did not include an authorization code."
        ))
    })
}

#[cfg(test)]
fn parse_oauth_callback_request(
    request_line: &str,
    expected_path: &str,
    expected_state: &str,
) -> anyhow::Result<String> {
    parse_oauth_callback_request_classified(request_line, expected_path, expected_state).map_err(
        |error| match error {
            OAuthCallbackError::InvalidState(message) => anyhow::anyhow!(message),
            OAuthCallbackError::Fatal(error) => error,
        },
    )
}

fn parse_query_params(query: &str) -> anyhow::Result<HashMap<String, String>> {
    let mut params = HashMap::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        params.insert(percent_decode(key)?, percent_decode(value)?);
    }
    Ok(params)
}

fn percent_decode(input: &str) -> anyhow::Result<String> {
    let mut output = Vec::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                output.push(b' ');
                index += 1;
            }
            b'%' => {
                if index + 2 >= bytes.len() {
                    anyhow::bail!("Invalid percent-encoded value in OAuth callback.");
                }
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3])?;
                let value = u8::from_str_radix(hex, 16).map_err(|_| {
                    anyhow::anyhow!("Invalid percent-encoded value in OAuth callback.")
                })?;
                output.push(value);
                index += 3;
            }
            other => {
                output.push(other);
                index += 1;
            }
        }
    }

    Ok(String::from_utf8(output)?)
}

fn html_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn generate_oauth_state() -> String {
    random_hex_nonce()
}

fn generate_pkce_code_verifier() -> String {
    // RFC 7636 requires 43-128 characters from ALPHA / DIGIT / "-" / "." / "_" / "~".
    // A 32-byte random value hex-encoded to 64 characters satisfies this and is accepted by ServiceNow.
    random_hex_nonce()
}

fn random_hex_nonce() -> String {
    let bytes: [u8; 32] = rand::random();
    let mut nonce = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut nonce, "{byte:02x}");
    }
    nonce
}

/// Output and verification settings shared by the `auth login` branches.
struct LoginOutput<'a> {
    format: &'a OutputFormat,
    instance: Option<&'a str>,
    timeout_secs: Option<u64>,
    verify: bool,
}

/// Finish a login that stored a secret without contacting the instance.
///
/// Unless `--no-verify` was given, makes one identity request with the stored
/// credentials. Reports `status: "verified"` with the session user on success,
/// or `status: "stored"` otherwise. A failed verification keeps the stored
/// secret (so a transient network error does not discard a correct one and a
/// retry needs no re-entry), prints `verified: false` with the error code, and
/// returns the error so the process exits non-zero.
async fn report_stored_login(
    profile_name: &str,
    mut result: serde_json::Value,
    output: &LoginOutput<'_>,
) -> anyhow::Result<()> {
    if !output.verify {
        result["status"] = "stored".into();
        return output::print_output(&result, output.format);
    }

    match verify_credentials(profile_name, output.instance, output.timeout_secs).await {
        Ok((client, user)) => {
            result["status"] = "verified".into();
            result["instance"] = client.base_url().into();
            result["verified_user"] = user.as_ref().map(|u| u.user_name.clone()).into();
            result["verified_user_sys_id"] = user.map(|u| u.sys_id).into();
            output::print_output(&result, output.format)
        }
        Err(error) => {
            result["status"] = "stored".into();
            result["verified"] = false.into();
            result["verification_error"] = verification_error_code(&error).into();
            output::print_output(&result, output.format)?;
            Err(error)
        }
    }
}

/// Make one authenticated identity request with the profile's current credentials.
async fn verify_credentials(
    profile_name: &str,
    instance: Option<&str>,
    timeout_secs: Option<u64>,
) -> anyhow::Result<(
    crate::client::SnowClient,
    Option<crate::client::CurrentUser>,
)> {
    let mut client =
        crate::client::build_client_with_timeout(profile_name, instance, timeout_secs)?;
    let user = client.current_user().await?;
    Ok((client, user))
}

/// The OAuth app an authorization-code login went through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CodeLoginApp {
    /// The ServiceNow SDK app (`--sdk-oauth`).
    ServiceNowSdk,
    /// The app named by the profile's `client_id`, with a loopback callback.
    ProfileClient,
}

/// Add a next step to a rejected authorization-code token exchange.
///
/// The token endpoint only names an RFC 6749 error, which says little to
/// someone who just approved access in the browser. The hint goes into the
/// error `detail`; the code, status and message stay as ServiceNow reported
/// them. Errors that are not API errors pass through unchanged.
fn explain_code_exchange_failure(
    error: anyhow::Error,
    profile_name: &str,
    app: CodeLoginApp,
) -> anyhow::Error {
    let mut api = match error.downcast::<crate::client::error::ApiError>() {
        Ok(api) => api,
        Err(error) => return error,
    };
    if let Some(hint) = code_exchange_hint(&api, profile_name, app) {
        api.detail = Some(hint);
    }
    api.into()
}

fn code_exchange_hint(
    api: &crate::client::error::ApiError,
    profile_name: &str,
    app: CodeLoginApp,
) -> Option<String> {
    let retry = match app {
        CodeLoginApp::ServiceNowSdk => {
            format!("snow-cli auth login --profile {profile_name} --sdk-oauth")
        }
        CodeLoginApp::ProfileClient => format!("snow-cli auth login --profile {profile_name}"),
    };
    let hint = match (api.oauth_error(), app) {
        (Some("invalid_grant"), CodeLoginApp::ServiceNowSdk) => format!(
            "ServiceNow rejected the authorization code. A code works once and expires after a \
             few minutes. Run `{retry}` again and paste only the new code, right away."
        ),
        (Some("invalid_grant"), CodeLoginApp::ProfileClient) => format!(
            "ServiceNow rejected the authorization code. Run `{retry}` again; if it keeps \
             failing, check that the OAuth app's redirect URL matches the profile's redirect settings."
        ),
        (Some("invalid_client" | "unauthorized_client"), CodeLoginApp::ServiceNowSdk) => format!(
            "This instance did not accept the client ID. The profile's client_id must be \
             {SDK_OAUTH_CLIENT_ID}, and an admin must find an active \"ServiceNow SDK\" entry \
             under System OAuth > Application Registry."
        ),
        (Some("invalid_client" | "unauthorized_client"), CodeLoginApp::ProfileClient) => {
            "This instance did not accept the OAuth client. Check the profile's client_id, and \
             the client secret for a confidential app, under System OAuth > Application Registry."
                .to_string()
        }
        (Some("invalid_scope"), _) => {
            "The OAuth app does not allow the requested scope. Change the profile's oauth_scope \
             to one the app allows, or remove it."
                .to_string()
        }
        (Some("access_denied" | "server_error"), _) | (None, _)
            if matches!(api.status, 401 | 403) =>
        {
            format!(
                "ServiceNow refused to issue a token for this user. Usually the account lacks a \
                 role this instance requires for OAuth or REST API access, or it is locked or \
                 inactive. Ask a ServiceNow admin to compare its roles with a colleague who can \
                 sign in.{}",
                sdk_role_hint(app)
            )
        }
        _ => return None,
    };
    Some(hint)
}

/// Add a next step when the identity request after an authorization-code
/// login fails.
///
/// At this point ServiceNow has issued a token, so a 401 or 403 almost always
/// means the user may sign in but not use the REST API: a role is missing or
/// an access policy blocks the app. The token stays stored, so the user only
/// needs to re-check once an admin has fixed the account.
fn explain_oauth_verification_failure(
    error: anyhow::Error,
    profile_name: &str,
    app: CodeLoginApp,
) -> anyhow::Error {
    let mut api = match error.downcast::<crate::client::error::ApiError>() {
        Ok(api) => api,
        Err(error) => return error,
    };
    let role_hint = sdk_role_hint(app);
    let recheck = format!("snow-cli auth status --verify --profile {profile_name}");
    let hint = match api.status {
        401 => Some(format!(
            "ServiceNow issued a token but rejected it on the REST API. The user probably lacks \
             a role this instance requires for REST API access.{role_hint} The token is stored; \
             once an admin has fixed the roles, run `{recheck}`."
        )),
        403 => Some(format!(
            "Sign-in worked, but this user may not read its own user record over the REST API, \
             so a role is probably missing.{role_hint} The token is stored; once an admin has \
             fixed the roles, run `{recheck}`."
        )),
        _ => None,
    };
    if let Some(hint) = hint {
        api.detail = Some(hint);
    }
    api.into()
}

/// Role most likely missing when a `--sdk-oauth` login is refused or its
/// token is rejected.
///
/// Reported for a user whose `--sdk-oauth` login failed until it was granted;
/// ServiceNow's SDK documentation does not name it (it lists `admin` for the
/// SDK OAuth login), so hints present it as the first thing to check, not as
/// a certainty.
const SDK_OAUTH_LIKELY_MISSING_ROLE: &str = "sdk_support_admin";

/// A sentence naming [`SDK_OAUTH_LIKELY_MISSING_ROLE`] for `--sdk-oauth`
/// logins, or nothing for a profile's own OAuth app.
fn sdk_role_hint(app: CodeLoginApp) -> String {
    match app {
        CodeLoginApp::ServiceNowSdk => {
            format!(" For the ServiceNow SDK app, check `{SDK_OAUTH_LIKELY_MISSING_ROLE}` first.")
        }
        CodeLoginApp::ProfileClient => String::new(),
    }
}

fn store_basic_login(
    profile_name: &str,
    instance: &str,
    username: Option<&str>,
    password: &str,
    also_now_sdk: bool,
    now_sdk_alias: Option<&str>,
    set_now_sdk_default: bool,
) -> anyhow::Result<()> {
    let username = username.ok_or_else(|| {
        anyhow::anyhow!(
            "Basic auth profile '{}' is missing a username. Use `snow-cli profile edit {} --username <user>` first.",
            profile_name,
            profile_name,
        )
    })?;

    let existing_password = credentials::snapshot_stored_credential(profile_name, "password")?;
    // The now-sdk save is the last step and atomic, so it never needs a
    // rollback; a failure there only restores snow-cli's own credential.
    let write_result = (|| -> anyhow::Result<()> {
        credentials::store_credential(profile_name, "password", password)?;

        if also_now_sdk {
            let alias_name = now_sdk_alias.unwrap_or(profile_name);
            let mut store = now_sdk::load_store()?;
            now_sdk::upsert_basic_alias(
                &mut store,
                alias_name,
                instance,
                username,
                password,
                set_now_sdk_default,
            );
            now_sdk::save_store(&store)?;
        }

        Ok(())
    })();

    match write_result {
        Ok(()) => Ok(()),
        Err(error) => {
            credentials::restore_stored_credential(
                profile_name,
                "password",
                existing_password.as_deref(),
            )?;
            Err(error)
        }
    }
}

/// Resolve a secret value: use the provided flag value, prompt interactively
/// if stdin is a TTY, or return an error with a usage hint.
fn resolve_secret<F>(
    flag_value: Option<String>,
    stdin_flag: bool,
    prompt: &str,
    is_tty: bool,
    error_msg: F,
) -> anyhow::Result<String>
where
    F: FnOnce() -> String,
{
    if let Some(value) = flag_value {
        if value.is_empty() {
            anyhow::bail!("Empty credential provided. Aborting.");
        }
        return Ok(value);
    }

    if stdin_flag {
        return read_secret_from_stdin("credential");
    }

    if is_tty {
        let value = rpassword::prompt_password(prompt)?;
        if value.is_empty() {
            anyhow::bail!("Empty credential provided. Aborting.");
        }
        return Ok(value);
    }

    anyhow::bail!("{}", error_msg());
}

fn resolve_optional_secret(
    flag_value: Option<String>,
    stdin_flag: bool,
) -> anyhow::Result<Option<String>> {
    match flag_value {
        Some(value) if value.is_empty() => anyhow::bail!("Empty credential provided. Aborting."),
        Some(value) => Ok(Some(value)),
        None if stdin_flag => Ok(Some(read_secret_from_stdin("credential")?)),
        None => Ok(None),
    }
}

/// Largest secret accepted on stdin. Passwords, tokens, client secrets,
/// authorization codes and session cookies are far smaller; the bound keeps a
/// mistaken pipe from producing a vault larger than its read limit.
const MAX_STDIN_SECRET_BYTES: u64 = 64 * 1024;

fn read_secret_from_stdin(label: &str) -> anyhow::Result<String> {
    let buf = crate::cli::io::read_to_string_limited(
        std::io::stdin().lock(),
        MAX_STDIN_SECRET_BYTES,
        &format!("The {label} on stdin"),
    )?;
    let value = crate::cli::io::strip_byte_order_marks(&buf)
        .trim_end_matches(['\r', '\n'])
        .to_string();
    if value.is_empty() {
        anyhow::bail!("Empty {} provided on stdin. Aborting.", label);
    }
    Ok(value)
}

/// `auth logout` — Remove stored credentials for the active profile.
///
/// Removes all credential types associated with the profile's auth method.
async fn handle_logout(profile_name: &str, format: &OutputFormat) -> anyhow::Result<()> {
    let config = AppConfig::load()?;
    let profile = config
        .active_profile(Some(profile_name))
        .ok_or_else(|| anyhow::anyhow!("{}", config.profile_not_found_message(profile_name)))?;

    // Delete all credential types for this auth method in one atomic update
    let mut cred_types = credentials::credential_types_for_profile(profile);
    if uses_authorization_code_grant(profile) && !cred_types.contains(&"client_secret") {
        cred_types.push("client_secret");
    }
    credentials::delete_credentials(profile_name, &cred_types)?;

    tracing::info!("Credentials removed for profile '{}'", profile_name);

    let result = serde_json::json!({
        "status": "logged_out",
        "profile": profile_name,
    });
    output::print_output(&result, format)
}

/// `auth status` — Report whether credentials are available for the active profile.
///
/// `credentials_present` only means a credential is stored or set in the
/// environment; it says nothing about whether the instance accepts it. With
/// `verify`, one authenticated identity request is made and the outcome is
/// reported as `verified`, together with the session user, its round-trip
/// latency, and a best-effort build tag. A failed verification also returns
/// the underlying error so the process exits non-zero with the structured
/// error on stderr.
async fn handle_status(
    profile_name: &str,
    format: &OutputFormat,
    instance: Option<&str>,
    timeout_secs: Option<u64>,
    verify: bool,
) -> anyhow::Result<()> {
    let config = AppConfig::load()?;
    let profile = config
        .active_profile(Some(profile_name))
        .ok_or_else(|| anyhow::anyhow!("{}", config.profile_not_found_message(profile_name)))?;

    let resolved_store = crate::config::vault::resolve_mode()?;

    let mut result = serde_json::Map::new();
    result.insert("profile".into(), profile_name.into());
    result.insert(
        "instance".into(),
        instance.unwrap_or(&profile.instance).into(),
    );
    result.insert(
        "auth_method".into(),
        serde_json::to_value(&profile.auth_method)?,
    );
    result.insert("cli_version".into(), env!("CARGO_PKG_VERSION").into());
    result.insert(
        "credential_store".into(),
        resolved_store.mode.as_str().into(),
    );

    // Browser-session auth is special: credentials are never stored; the env var is checked instead.
    let credentials_present = if profile.auth_method == AuthMethod::BrowserSession {
        let env_set = crate::auth::browser_session::BrowserSessionAuth::is_env_var_set();
        result.insert("credential_types".into(), serde_json::json!([]));
        result.insert(
            "session_cookie_env_var".into(),
            "SNOW_SESSION_COOKIE".into(),
        );
        result.insert("session_cookie_set".into(), env_set.into());
        result.insert(
            "note".into(),
            "Browser session tokens are not stored. Set SNOW_SESSION_COOKIE for authenticated requests.".into(),
        );
        env_set
    } else {
        let cred_types = credentials::credential_types_for_profile(profile);
        let mut present = true;
        for ct in &cred_types {
            if !credentials::check_credential_present(profile_name, ct)? {
                present = false;
            }
        }
        result.insert(
            "credential_types".into(),
            serde_json::to_value(&cred_types)?,
        );
        present
    };
    // Deliberately not called `authenticated`: a stored credential says nothing
    // about whether the instance accepts it. `--verify` reports `verified`.
    result.insert("credentials_present".into(), credentials_present.into());
    result.insert("username".into(), serde_json::to_value(&profile.username)?);

    let mut warnings = detect_path_binary_warnings(
        std::env::current_exe().ok().as_deref(),
        std::env::var_os("PATH").as_deref(),
    );
    if !credentials_present
        && let Some(hint) = crate::config::vault::legacy_keychain_vault_mismatch_hint()
    {
        warnings.push(hint.trim().to_string());
    }
    if !warnings.is_empty() {
        for warning in &warnings {
            tracing::warn!("{warning}");
        }
        result.insert("warnings".into(), serde_json::to_value(&warnings)?);
    }

    if !verify {
        return output::print_output(&result, format);
    }

    let started = std::time::Instant::now();
    let verification = verify_credentials(profile_name, instance, timeout_secs).await;

    match verification {
        Ok((mut client, user)) => {
            let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            let build = client.build_tag().await.unwrap_or_else(|error| {
                tracing::debug!(error = %error, "Instance build tag is not readable");
                None
            });
            result.insert("verified".into(), true.into());
            result.insert(
                "verified_user".into(),
                user.as_ref().map(|user| user.user_name.clone()).into(),
            );
            result.insert(
                "verified_user_sys_id".into(),
                user.map(|user| user.sys_id).into(),
            );
            result.insert("latency_ms".into(), latency_ms.into());
            result.insert("build".into(), build.into());
            output::print_output(&result, format)
        }
        Err(error) => {
            result.insert("verified".into(), false.into());
            result.insert(
                "verification_error".into(),
                verification_error_code(&error).into(),
            );
            output::print_output(&result, format)?;
            Err(error)
        }
    }
}

/// Stable code for a failed `auth status --verify` request.
fn verification_error_code(error: &anyhow::Error) -> String {
    error
        .downcast_ref::<crate::client::error::ApiError>()
        .map_or_else(|| "REQUEST_FAILED".to_string(), |api| api.code.clone())
}

#[cfg(windows)]
const CLI_BINARY_NAME: &str = "snow-cli.exe";
#[cfg(not(windows))]
const CLI_BINARY_NAME: &str = "snow-cli";

#[cfg(windows)]
const RO_BINARY_NAME: &str = "snow-cli-ro.exe";
#[cfg(not(windows))]
const RO_BINARY_NAME: &str = "snow-cli-ro";

#[cfg(unix)]
fn is_executable_file(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .ok()
        .is_some_and(|meta| meta.is_file() && (meta.permissions().mode() & 0o111 != 0))
}

#[cfg(not(unix))]
fn is_executable_file(path: &std::path::Path) -> bool {
    std::fs::metadata(path)
        .ok()
        .is_some_and(|meta| meta.is_file())
}

fn find_binaries_on_path(
    path_env: &std::ffi::OsStr,
    binary_name: &str,
) -> Vec<(std::path::PathBuf, std::path::PathBuf)> {
    let mut found: Vec<(std::path::PathBuf, std::path::PathBuf)> = Vec::new();
    for dir in std::env::split_paths(path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(binary_name);
        if !is_executable_file(&candidate) {
            continue;
        }
        let canonical = std::fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone());
        if !found.iter().any(|(_, existing)| existing == &canonical) {
            found.push((candidate, canonical));
        }
    }
    found
}

/// Detect shadowed or split `snow-cli` / `snow-cli-ro` installations on `PATH`
/// using filesystem checks only (no subprocesses).
fn detect_path_binary_warnings(
    current_exe: Option<&std::path::Path>,
    path_env: Option<&std::ffi::OsStr>,
) -> Vec<String> {
    let Some(path_env) = path_env else {
        return Vec::new();
    };

    let cli_hits = find_binaries_on_path(path_env, CLI_BINARY_NAME);
    let ro_hits = find_binaries_on_path(path_env, RO_BINARY_NAME);
    let mut warnings = Vec::new();

    match (cli_hits.first(), ro_hits.first()) {
        (Some((cli_raw, cli_canon)), Some((ro_raw, ro_canon))) => {
            if cli_canon.parent() != ro_canon.parent() {
                warnings.push(format!(
                    "Sibling binaries resolve to different directories on PATH (snow-cli: {}, snow-cli-ro: {}); one may be an older shadowed install using a different credential store. Remove stale copies so both binaries come from the same release.",
                    cli_raw.display(),
                    ro_raw.display()
                ));
            }
        }
        (Some((cli_raw, cli_canon)), None) => {
            if let Some(exe) = current_exe
                && exe.file_name().and_then(|n| n.to_str()) == Some(RO_BINARY_NAME)
            {
                let exe_canon = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
                if exe_canon.parent() != cli_canon.parent() {
                    warnings.push(format!(
                        "Running snow-cli-ro ({}) from a different directory than snow-cli on PATH ({}); one may be an older shadowed install. Ensure both binaries come from the same release.",
                        exe.display(),
                        cli_raw.display()
                    ));
                }
            }
        }
        (None, Some((ro_raw, ro_canon))) => {
            if let Some(exe) = current_exe
                && exe.file_name().and_then(|n| n.to_str()) == Some(CLI_BINARY_NAME)
            {
                let exe_canon = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
                if exe_canon.parent() != ro_canon.parent() {
                    warnings.push(format!(
                        "Running snow-cli ({}) from a different directory than snow-cli-ro on PATH ({}); one may be an older shadowed install. Ensure both binaries come from the same release.",
                        exe.display(),
                        ro_raw.display()
                    ));
                }
            }
        }
        (None, None) => {}
    }

    if let Some(exe) = current_exe {
        let exe_name = exe.file_name().and_then(|n| n.to_str());
        let exe_canon = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
        let own_hit = if exe_name == Some(CLI_BINARY_NAME) {
            Some(("snow-cli", cli_hits.first()))
        } else if exe_name == Some(RO_BINARY_NAME) {
            Some(("snow-cli-ro", ro_hits.first()))
        } else {
            None
        };
        if let Some((label, Some((path_raw, path_canon)))) = own_hit
            && &exe_canon != path_canon
        {
            warnings.push(format!(
                "Running {label} ({}) differs from {label} on PATH ({}); one may be an older install using a different credential store. Invoke the binary on PATH or remove stale copies.",
                exe.display(),
                path_raw.display()
            ));
        }
    }

    for (label, hits) in [("snow-cli", &cli_hits), ("snow-cli-ro", &ro_hits)] {
        if hits.len() > 1 {
            let paths = hits
                .iter()
                .map(|(raw, _)| raw.display().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            warnings.push(format!(
                "Multiple {label} binaries found on PATH ({paths}); the first entry shadows later installs and may differ in CLI version or credential store."
            ));
        }
    }

    warnings
}

/// `auth token` — Print the stored credential to stdout for piping.
///
/// This is useful for integrating with other tools:
/// ```bash
/// curl -H "Authorization: Basic $(snow-cli auth token)" https://...
/// ```
async fn handle_token(profile_name: &str, reveal: bool) -> anyhow::Result<()> {
    let config = AppConfig::load()?;
    let profile = config
        .active_profile(Some(profile_name))
        .ok_or_else(|| anyhow::anyhow!("{}", config.profile_not_found_message(profile_name)))?;

    anyhow::ensure!(
        profile.auth_method != AuthMethod::NativeSession,
        "Native session credentials are not exported; use the session profile directly"
    );
    // Only OAuth2 yields a short-lived token. Anything else is the long-lived
    // credential itself (Basic is a reversible encoding of the password), so it
    // must be requested explicitly; checked before any keychain read.
    anyhow::ensure!(
        reveal || profile.auth_method == AuthMethod::Oauth2,
        crate::models::validation::ValidationError::new(
            "auth token prints a short-lived token only for OAuth2 profiles; this profile's token is its long-lived credential. Pass --reveal to print it anyway."
        )
    );
    match &profile.auth_method {
        crate::config::profile::AuthMethod::Basic => {
            let credential =
                credentials::get_credential(profile_name, "password")?.ok_or_else(|| {
                    let hint = crate::config::vault::missing_credential_hint()
                        .unwrap_or_default();
                    crate::auth::AuthenticationError::new(format!(
                        "No credentials stored for profile '{profile_name}'. Run `snow-cli auth login --profile {profile_name}` first.{hint}"
                    ))
                })?;
            let username = profile.username.as_deref().unwrap_or("");
            use base64::Engine;
            let encoded = base64::engine::general_purpose::STANDARD
                .encode(format!("{username}:{credential}"));
            write_token_stdout(&encoded)?;
        }
        crate::config::profile::AuthMethod::Oauth2 => {
            let auth = OAuth2Auth::new(profile_name, profile)
                .map_err(crate::auth::classify_auth_failure)?;
            let headers = auth
                .authenticate()
                .await
                .map_err(crate::auth::classify_auth_failure)?;
            let authorization = headers
                .get(http::header::AUTHORIZATION)
                .ok_or_else(|| {
                    anyhow::anyhow!("OAuth authenticator did not return an Authorization header.")
                })?
                .to_str()?;
            let access_token = authorization
                .strip_prefix("Bearer ")
                .unwrap_or(authorization);
            write_token_stdout(access_token)?;
        }
        crate::config::profile::AuthMethod::BrowserSession => {
            let credential = credentials::env_fallback(profile_name, "session_cookie")
                .ok_or_else(|| {
                    crate::auth::AuthenticationError::new(format!(
                        "No ServiceNow session cookie found for profile '{profile_name}'. Set SNOW_SESSION_COOKIE in your environment."
                    ))
                })?;
            write_token_stdout(&credential)?;
        }
        _ => {
            let primary_cred_type = credentials::credential_type_for_auth(&profile.auth_method);
            let credential = credentials::get_credential(profile_name, primary_cred_type)?
                .ok_or_else(|| {
                    let hint = crate::config::vault::missing_credential_hint()
                        .unwrap_or_default();
                    crate::auth::AuthenticationError::new(format!(
                        "No credentials stored for profile '{profile_name}'. Run `snow-cli auth login --profile {profile_name}` first.{hint}"
                    ))
                })?;
            write_token_stdout(&credential)?;
        }
    }

    Ok(())
}

/// Write an explicitly requested token or `--reveal`ed credential directly to
/// stdout as raw bytes (for piping into other tools) without invoking print
/// macros or panicking on a closed downstream pipe.
fn write_token_stdout(value: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(value.as_bytes())?;
    stdout.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn make_profile(auth_method: AuthMethod, grant_type: Option<OAuthGrantType>) -> Profile {
        Profile {
            instance: "https://test.service-now.com".to_string(),
            auth_method,
            username: Some("admin".to_string()),
            client_id: Some("client123".to_string()),
            oauth_grant_type: grant_type,
            oauth_scope: None,
            oauth_redirect_host: None,
            oauth_redirect_port: None,
            oauth_redirect_path: None,
            cert_path: None,
            key_path: None,
            sso_login_url: None,
        }
    }

    #[test]
    fn test_validate_session_cookie_accepts_jsessionid() {
        let cookie =
            validate_session_cookie("JSESSIONID=session123; glide_user_route=route".to_string())
                .unwrap();
        assert_eq!(cookie, "JSESSIONID=session123; glide_user_route=route");
    }

    #[test]
    fn test_validate_session_cookie_rejects_missing_jsessionid() {
        let err = validate_session_cookie("glide_user_route=route".to_string())
            .unwrap_err()
            .to_string();
        assert!(err.contains("JSESSIONID"));
    }

    #[test]
    fn test_credential_types_basic() {
        let profile = make_profile(AuthMethod::Basic, None);
        assert_eq!(
            credentials::credential_types_for_profile(&profile),
            vec!["password"]
        );
    }

    #[test]
    fn test_credential_types_api_key() {
        let profile = make_profile(AuthMethod::ApiKey, None);
        assert_eq!(
            credentials::credential_types_for_profile(&profile),
            vec!["api_token"]
        );
    }

    #[test]
    fn test_credential_types_oauth2_client_credentials() {
        let profile = make_profile(AuthMethod::Oauth2, Some(OAuthGrantType::ClientCredentials));
        assert_eq!(
            credentials::credential_types_for_profile(&profile),
            vec!["client_secret"]
        );
    }

    #[test]
    fn test_credential_types_oauth2_password() {
        let profile = make_profile(AuthMethod::Oauth2, Some(OAuthGrantType::Password));
        assert_eq!(
            credentials::credential_types_for_profile(&profile),
            vec!["client_secret", "password"]
        );
    }

    #[test]
    fn test_credential_types_oauth2_default_grant() {
        // No grant type set — should default to client_credentials
        let profile = make_profile(AuthMethod::Oauth2, None);
        assert_eq!(
            credentials::credential_types_for_profile(&profile),
            vec!["client_secret"]
        );
    }

    #[test]
    fn test_credential_types_oauth2_authorization_code() {
        let profile = make_profile(AuthMethod::Oauth2, Some(OAuthGrantType::AuthorizationCode));
        assert_eq!(
            credentials::credential_types_for_profile(&profile),
            vec!["oauth_token"]
        );
    }

    #[test]
    fn test_parse_oauth_callback_request_extracts_code() {
        let code = parse_oauth_callback_request(
            "GET /oauth/callback?code=abc%20123&state=state-xyz HTTP/1.1",
            "/oauth/callback",
            "state-xyz",
        )
        .unwrap();
        assert_eq!(code, "abc 123");
    }

    #[test]
    fn test_parse_oauth_callback_request_rejects_state_mismatch() {
        let err = parse_oauth_callback_request(
            "GET /oauth/callback?code=abc&state=wrong HTTP/1.1",
            "/oauth/callback",
            "expected",
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("state"));
    }

    #[test]
    fn test_parse_oauth_callback_request_reports_servicenow_error() {
        let err = parse_oauth_callback_request(
            "GET /oauth/callback?error=access_denied&error_description=Denied+by+user&state=state-xyz HTTP/1.1",
            "/oauth/callback",
            "state-xyz",
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("access_denied"));
        assert!(err.contains("Denied by user"));
    }

    #[test]
    fn test_generate_oauth_state_returns_hex_nonce() {
        let state = generate_oauth_state();
        assert_eq!(state.len(), 64);
        assert!(state.chars().all(|ch| ch.is_ascii_hexdigit()));
    }

    #[test]
    fn test_generate_pkce_code_verifier_is_valid_length_and_charset() {
        let verifier = generate_pkce_code_verifier();
        assert_eq!(verifier.len(), 64);
        assert!(verifier.chars().all(|ch| ch.is_ascii_hexdigit()));
    }

    #[test]
    fn test_validate_authorization_code_trims_and_rejects_empty() {
        assert_eq!(validate_authorization_code("  abc123\n").unwrap(), "abc123");
        let err = validate_authorization_code(" \r\n")
            .unwrap_err()
            .to_string();
        assert!(err.contains("Empty authorization code"));
    }

    #[test]
    fn test_manual_code_source_requires_stdin_flag_or_terminal() {
        assert_eq!(
            manual_code_source(true, false).unwrap(),
            ManualCodeSource::Stdin
        );
        assert_eq!(
            manual_code_source(true, true).unwrap(),
            ManualCodeSource::Stdin
        );
        assert_eq!(
            manual_code_source(false, true).unwrap(),
            ManualCodeSource::Prompt
        );
        let err = manual_code_source(false, false).unwrap_err().to_string();
        assert!(err.contains("--code-stdin"));
    }

    #[test]
    fn test_uses_authorization_code_grant() {
        assert!(uses_authorization_code_grant(&make_profile(
            AuthMethod::Oauth2,
            Some(OAuthGrantType::AuthorizationCode)
        )));
        assert!(!uses_authorization_code_grant(&make_profile(
            AuthMethod::Oauth2,
            None
        )));
        assert!(!uses_authorization_code_grant(&make_profile(
            AuthMethod::Basic,
            None
        )));
    }

    #[tokio::test]
    async fn test_sdk_manual_code_login_stops_when_code_input_fails() {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::any())
            .respond_with(wiremock::ResponseTemplate::new(500))
            .expect(0)
            .mount(&server)
            .await;
        let mut profile = make_profile(AuthMethod::Oauth2, Some(OAuthGrantType::AuthorizationCode));
        profile.instance = server.uri();

        let err = run_oauth_sdk_manual_code_login(&profile, None, true, || {
            anyhow::bail!("Empty authorization code provided. Aborting.")
        })
        .await
        .unwrap_err()
        .to_string();

        assert!(err.contains("Empty authorization code"));
    }

    #[test]
    fn test_credential_types_mtls() {
        let profile = make_profile(AuthMethod::Mtls, None);
        assert_eq!(
            credentials::credential_types_for_profile(&profile),
            vec!["cert_passphrase"]
        );
    }

    #[test]
    fn test_credential_types_browser_session() {
        let profile = make_profile(AuthMethod::BrowserSession, None);
        // Browser session tokens are not stored in keychain, so no credential types.
        assert_eq!(
            credentials::credential_types_for_profile(&profile),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn test_format_oauth_redirect_uri_brackets_ipv6() {
        assert_eq!(
            format_oauth_redirect_uri("::1", 8080, "/oauth/callback"),
            "http://[::1]:8080/oauth/callback"
        );
        assert_eq!(
            format_oauth_redirect_uri("127.0.0.1", 8080, "/oauth/callback"),
            "http://127.0.0.1:8080/oauth/callback"
        );
        assert_eq!(
            format_oauth_redirect_uri("localhost", 8080, "/oauth/callback"),
            "http://localhost:8080/oauth/callback"
        );
    }

    #[test]
    fn test_parse_oauth_callback_request_validates_state_before_error() {
        let err = parse_oauth_callback_request(
            "GET /oauth/callback?error=access_denied&state=wrong HTTP/1.1",
            "/oauth/callback",
            "expected-state",
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("state"), "expected state error, got: {err}");

        let err = parse_oauth_callback_request(
            "GET /oauth/callback?error=access_denied HTTP/1.1",
            "/oauth/callback",
            "expected-state",
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("state"),
            "expected missing state error, got: {err}"
        );
    }

    #[tokio::test]
    async fn test_wait_for_oauth_redirect_ignores_favicon_and_accepts_callback() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            wait_for_oauth_redirect_with_timeout(
                listener,
                "/oauth/callback",
                "state-123",
                Duration::from_secs(5),
            )
            .await
        });

        // Browser probes /favicon.ico first; listener must return 404 and keep waiting.
        let mut favicon_client = tokio::net::TcpStream::connect(addr).await.unwrap();
        favicon_client
            .write_all(b"GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .await
            .unwrap();
        let mut favicon_resp = String::new();
        favicon_client
            .read_to_string(&mut favicon_resp)
            .await
            .unwrap();
        assert!(
            favicon_resp.starts_with("HTTP/1.1 404 Not Found"),
            "{favicon_resp}"
        );

        // Real OAuth callback arrives next and succeeds.
        let mut callback_client = tokio::net::TcpStream::connect(addr).await.unwrap();
        callback_client
            .write_all(
                b"GET /oauth/callback?code=auth-code-xyz&state=state-123 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            )
            .await
            .unwrap();
        let mut callback_resp = String::new();
        callback_client
            .read_to_string(&mut callback_resp)
            .await
            .unwrap();
        assert!(
            callback_resp.starts_with("HTTP/1.1 200 OK"),
            "{callback_resp}"
        );

        let code = server.await.unwrap().unwrap();
        assert_eq!(code, "auth-code-xyz");
    }

    #[tokio::test]
    async fn test_wait_for_oauth_redirect_ignores_idle_socket_and_forged_state() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            wait_for_oauth_redirect_with_timeouts(
                listener,
                "/oauth/callback",
                "state-good",
                Duration::from_secs(5),
                Duration::from_millis(120),
            )
            .await
        });

        // 1. Idle speculative browser pre-connect stays open without sending bytes.
        let _idle_socket = tokio::net::TcpStream::connect(addr).await.unwrap();

        // 2. Forged/wrong state probe must receive 400 and NOT abort the login.
        let mut forged_client = tokio::net::TcpStream::connect(addr).await.unwrap();
        forged_client
            .write_all(
                b"GET /oauth/callback?error=access_denied&state=wrong HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            )
            .await
            .unwrap();
        let mut forged_resp = String::new();
        forged_client
            .read_to_string(&mut forged_resp)
            .await
            .unwrap();
        assert!(
            forged_resp.starts_with("HTTP/1.1 400 Bad Request"),
            "{forged_resp}"
        );

        // 3. Genuine callback with matching state arrives next and succeeds.
        let mut good_client = tokio::net::TcpStream::connect(addr).await.unwrap();
        good_client
            .write_all(
                b"GET /oauth/callback?code=real-code&state=state-good HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            )
            .await
            .unwrap();
        let mut good_resp = String::new();
        good_client.read_to_string(&mut good_resp).await.unwrap();
        assert!(good_resp.starts_with("HTTP/1.1 200 OK"), "{good_resp}");

        let code = server.await.unwrap().unwrap();
        assert_eq!(code, "real-code");
    }

    #[cfg(unix)]
    #[test]
    fn test_detect_path_binary_warnings_flags_split_and_duplicate_installs() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let temp = tempfile::tempdir().unwrap();
        let cellar = temp.path().join("cellar/bin");
        let brew_bin = temp.path().join("homebrew/bin");
        let local_bin = temp.path().join("local/bin");
        std::fs::create_dir_all(&cellar).unwrap();
        std::fs::create_dir_all(&brew_bin).unwrap();
        std::fs::create_dir_all(&local_bin).unwrap();

        let make_exec = |path: &std::path::Path| {
            std::fs::write(path, "#!/bin/sh\n").unwrap();
            let mut perms = std::fs::metadata(path).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(path, perms).unwrap();
        };

        make_exec(&cellar.join(CLI_BINARY_NAME));
        make_exec(&cellar.join(RO_BINARY_NAME));
        symlink(cellar.join(CLI_BINARY_NAME), brew_bin.join(CLI_BINARY_NAME)).unwrap();
        symlink(cellar.join(RO_BINARY_NAME), brew_bin.join(RO_BINARY_NAME)).unwrap();

        // Single consistent symlinked install (Homebrew style) -> no warnings.
        let clean_path = std::env::join_paths([&brew_bin, &brew_bin]).unwrap();
        assert!(
            detect_path_binary_warnings(
                Some(&brew_bin.join(RO_BINARY_NAME)),
                Some(clean_path.as_os_str())
            )
            .is_empty()
        );

        // Explicitly invoking a stale binary outside PATH while PATH itself has a clean pair -> warns.
        let other_bin = temp.path().join("other/bin");
        std::fs::create_dir_all(&other_bin).unwrap();
        make_exec(&other_bin.join(RO_BINARY_NAME));
        let explicit_stale_warnings = detect_path_binary_warnings(
            Some(&other_bin.join(RO_BINARY_NAME)),
            Some(clean_path.as_os_str()),
        );
        assert!(
            explicit_stale_warnings
                .iter()
                .any(|w| w.contains("differs from snow-cli-ro on PATH")),
            "{explicit_stale_warnings:?}"
        );

        // Stale ~/.local/bin/snow-cli shadowing Homebrew snow-cli while snow-cli-ro comes from Homebrew.
        make_exec(&local_bin.join(CLI_BINARY_NAME));
        let shadowed_path = std::env::join_paths([&local_bin, &brew_bin]).unwrap();
        let warnings = detect_path_binary_warnings(
            Some(&brew_bin.join(RO_BINARY_NAME)),
            Some(shadowed_path.as_os_str()),
        );
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("Sibling binaries resolve to different directories")),
            "{warnings:?}"
        );
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("Multiple snow-cli binaries found on PATH")),
            "{warnings:?}"
        );
    }
}
