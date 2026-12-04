//! Credential storage backed by an encrypted local vault (`~/.servicenow/credentials.enc`)
//! with configurable key sources (`keyring` default, `file`, `env`, or `legacy-keychain`)
//! and environment variable fallback.
//!
//! Entries are keyed by `<profile>:<credential_type>`, for example:
//! `dev:password`, `prod:client_secret`, `staging:api_token`.
//!
//! ## Storage Modes
//!
//! - `keyring` (default): AES-256-GCM encrypted vault with a single 32-byte master
//!   key in the OS keychain (`service = "snow-cli"`, `account = "credentials-key"`
//!   for `~/.servicenow` or directory-scoped for custom `SNOW_CLI_CONFIG`). For
//!   `~/.servicenow` only, reads fall back transparently to legacy per-profile
//!   keychain entries, and deletes remove them too; a custom config copies
//!   them only through `profile storage migrate`. Then environment variables.
//! - `file`: AES-256-GCM encrypted vault with an owner-only key file
//!   (`~/.servicenow/credentials.key`, mode `0600` on Unix). Never touches the OS
//!   keychain.
//! - `env`: AES-256-GCM encrypted vault keyed by `SNOW_CLI_ENCRYPTION_KEY`. Never
//!   touches the OS keychain.
//! - `legacy-keychain`: legacy per-profile OS keychain entries (`snow-cli` /
//!   `<profile>:<credential_type>`).
//!
//! ## Environment Variable Fallback
//!
//! For headless/CI environments, individual credentials can also be provided via:
//!
//! - `SNOW_CLI_PASSWORD` — password for basic auth
//! - `SNOW_CLI_API_TOKEN` — API token
//! - `SNOW_CLI_CLIENT_SECRET` — OAuth2 client secret
//! - `SNOW_CLI_OAUTH_TOKEN` — persisted OAuth2 authorization-code token JSON
//! - `SNOW_SESSION_COOKIE` — browser session cookie

use std::path::Path;

use crate::config::encrypted_store::normalized_parent_dir;
use crate::config::error::ConfigError;
use crate::config::keychain;
use crate::config::profile::AppConfig;
use crate::config::vault::{self, CredentialStoreMode, VaultLookup};

pub(crate) const SERVICE_NAME: &str = "snow-cli";
pub const ALL_CREDENTIAL_TYPES: &[&str] = &[
    "password",
    "api_token",
    "client_secret",
    "oauth_token",
    "cert_passphrase",
    "saml_token",
    "session_cookie",
    "native_session",
];

/// Map credential type to its global environment variable name.
fn env_var_for(credential_type: &str) -> Option<&'static str> {
    match credential_type {
        "password" => Some("SNOW_CLI_PASSWORD"),
        "api_token" => Some("SNOW_CLI_API_TOKEN"),
        "client_secret" => Some("SNOW_CLI_CLIENT_SECRET"),
        "oauth_token" => Some("SNOW_CLI_OAUTH_TOKEN"),
        "session_cookie" => Some("SNOW_SESSION_COOKIE"),
        _ => None,
    }
}

fn env_var_suffix_for(credential_type: &str) -> Option<&'static str> {
    match credential_type {
        "password" => Some("PASSWORD"),
        "api_token" => Some("API_TOKEN"),
        "client_secret" => Some("CLIENT_SECRET"),
        "oauth_token" => Some("OAUTH_TOKEN"),
        "session_cookie" => Some("SESSION_COOKIE"),
        _ => None,
    }
}

/// Build the profile-scoped environment variable name, e.g.
/// `SNOW_CLI_PROFILE_PROD_PASSWORD` for profile `prod`.
pub(crate) fn scoped_env_var_name(profile: &str, credential_type: &str) -> Option<String> {
    let suffix = env_var_suffix_for(credential_type)?;
    let sanitized: String = profile
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() {
        return None;
    }
    Some(format!("SNOW_CLI_PROFILE_{sanitized}_{suffix}"))
}

fn read_non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

pub(crate) fn env_fallback(profile: &str, credential_type: &str) -> Option<String> {
    if let Some(scoped_name) = scoped_env_var_name(profile, credential_type)
        && let Some(value) = read_non_empty_env(&scoped_name)
    {
        tracing::debug!(
            env_var = %scoped_name,
            profile,
            "Retrieved credential from profile-scoped environment variable"
        );
        return Some(value);
    }

    let env_var = env_var_for(credential_type)?;
    let value = read_non_empty_env(env_var)?;
    tracing::debug!(
        env_var,
        profile,
        "Retrieved credential from global environment variable fallback"
    );
    Some(value)
}

/// Whether a vault mode also reads and deletes the legacy per-profile keychain
/// entries: only `keyring` mode, and only for the default config directory
/// (see [`vault::owns_legacy_entries`]).
fn uses_legacy_fallback(mode: CredentialStoreMode, config_dir: &Path) -> bool {
    mode == CredentialStoreMode::Keyring && vault::owns_legacy_entries(config_dir)
}

fn is_unreadable_vault_error(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<ConfigError>()
        .is_some_and(|cfg| cfg.code == vault::UNREADABLE_CODE)
}

/// Store a credential in the active credential store.
pub fn store_credential(profile: &str, credential_type: &str, value: &str) -> anyhow::Result<()> {
    store_credential_at(&AppConfig::config_path(), profile, credential_type, value)
}

/// [`store_credential`] for the config file at `config_path`.
pub fn store_credential_at(
    config_path: &Path,
    profile: &str,
    credential_type: &str,
    value: &str,
) -> anyhow::Result<()> {
    let key = format!("{profile}:{credential_type}");
    let mode = vault::resolve_mode_from_config_path(config_path)?.mode;

    if mode.uses_vault() {
        let config_dir = normalized_parent_dir(config_path);
        match vault::set_entry(mode, config_dir, &key, value) {
            Ok(()) => {
                tracing::debug!(
                    mode = mode.as_str(),
                    entry = %key,
                    "Stored credential in vault"
                );
                Ok(())
            }
            Err(error) => {
                tracing::warn!(
                    mode = mode.as_str(),
                    %error,
                    "Failed to store credential in vault; in headless environments use credential_store='file', 'env', or environment variables"
                );
                Err(error)
            }
        }
    } else {
        match keychain::set_password(SERVICE_NAME, &key, value) {
            Ok(()) => {
                tracing::debug!(entry = %key, "Stored credential in legacy keychain");
                Ok(())
            }
            Err(error) => {
                tracing::warn!(
                    %error,
                    "Failed to store credential in keychain; in headless environments use environment variables instead"
                );
                Err(error)
            }
        }
    }
}

/// Retrieve a credential from the active credential store, falling back to
/// legacy per-profile keychain entries (`keyring` mode, default config only)
/// and environment variables.
pub fn get_credential(profile: &str, credential_type: &str) -> anyhow::Result<Option<String>> {
    get_credential_at(&AppConfig::config_path(), profile, credential_type)
}

/// [`get_credential`] for the config file at `config_path`.
pub fn get_credential_at(
    config_path: &Path,
    profile: &str,
    credential_type: &str,
) -> anyhow::Result<Option<String>> {
    let key = format!("{profile}:{credential_type}");
    let mode = vault::resolve_mode_from_config_path(config_path)?.mode;
    let mut store_error: Option<anyhow::Error> = None;

    if mode.uses_vault() {
        let config_dir = normalized_parent_dir(config_path);
        match vault::get_entry(mode, config_dir, &key) {
            Ok(VaultLookup::Found(secret)) => {
                tracing::debug!(
                    mode = mode.as_str(),
                    entry = %key,
                    "Retrieved credential from vault"
                );
                return Ok(Some(secret));
            }
            Ok(VaultLookup::Missing) => {
                tracing::debug!(
                    mode = mode.as_str(),
                    entry = %key,
                    "No credential found in vault"
                );
            }
            Err(error) => {
                if is_unreadable_vault_error(&error) {
                    return Err(error);
                }
                tracing::debug!(
                    mode = mode.as_str(),
                    entry = %key,
                    %error,
                    "Vault read failed, trying fallbacks"
                );
                store_error = Some(error);
            }
        }

        if uses_legacy_fallback(mode, config_dir) {
            match keychain::get_password(SERVICE_NAME, &key) {
                Ok(Some(password)) => {
                    tracing::debug!(
                        entry = %key,
                        "Retrieved credential from legacy keychain fallback"
                    );
                    return Ok(Some(password));
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::debug!(
                        entry = %key,
                        %error,
                        "Legacy keychain fallback failed, trying env var fallback"
                    );
                    if store_error.is_none() {
                        store_error = Some(error);
                    }
                }
            }
        }
    } else {
        match keychain::get_password(SERVICE_NAME, &key) {
            Ok(Some(password)) => {
                tracing::debug!(entry = %key, "Retrieved credential from legacy keychain");
                return Ok(Some(password));
            }
            Ok(None) => {
                tracing::debug!(entry = %key, "No credential found in legacy keychain");
            }
            Err(error) => {
                tracing::debug!(
                    entry = %key,
                    %error,
                    "Keychain error, trying env var fallback"
                );
                store_error = Some(error);
            }
        }
    }

    if let Some(secret) = env_fallback(profile, credential_type) {
        return Ok(Some(secret));
    }

    if let Some(error) = store_error {
        return Err(error);
    }

    Ok(None)
}

/// Retrieve a credential directly from the backing store without env fallback.
pub fn snapshot_stored_credential(
    profile: &str,
    credential_type: &str,
) -> anyhow::Result<Option<String>> {
    snapshot_stored_credential_at(&AppConfig::config_path(), profile, credential_type)
}

/// [`snapshot_stored_credential`] for the config file at `config_path`.
pub fn snapshot_stored_credential_at(
    config_path: &Path,
    profile: &str,
    credential_type: &str,
) -> anyhow::Result<Option<String>> {
    let key = format!("{profile}:{credential_type}");
    let mode = vault::resolve_mode_from_config_path(config_path)?.mode;

    if mode.uses_vault() {
        let config_dir = normalized_parent_dir(config_path);
        match vault::get_entry(mode, config_dir, &key)? {
            VaultLookup::Found(secret) => Ok(Some(secret)),
            VaultLookup::Missing => {
                if uses_legacy_fallback(mode, config_dir) {
                    keychain::get_password(SERVICE_NAME, &key)
                } else {
                    Ok(None)
                }
            }
        }
    } else {
        keychain::get_password(SERVICE_NAME, &key)
    }
}

/// Restore a raw stored credential value without consulting env vars.
pub fn restore_stored_credential(
    profile: &str,
    credential_type: &str,
    value: Option<&str>,
) -> anyhow::Result<()> {
    restore_stored_credential_at(&AppConfig::config_path(), profile, credential_type, value)
}

/// [`restore_stored_credential`] for the config file at `config_path`.
pub fn restore_stored_credential_at(
    config_path: &Path,
    profile: &str,
    credential_type: &str,
    value: Option<&str>,
) -> anyhow::Result<()> {
    match value {
        Some(secret) => store_credential_at(config_path, profile, credential_type, secret),
        None => delete_credentials_at(config_path, profile, &[credential_type]),
    }
}

/// Delete a single credential from the active store (and legacy keychain in `keyring` mode).
pub fn delete_credential(profile: &str, credential_type: &str) -> anyhow::Result<()> {
    delete_credentials(profile, &[credential_type])
}

/// Delete multiple credential types for `profile` in a single atomic vault update.
///
/// In `keyring` mode for the default config directory, legacy per-profile
/// keychain entries are also deleted even if
/// the vault update fails, and any legacy deletion error (other than `NoEntry`, which
/// maps to `Ok(())`, and a host without platform keychain, see
/// [`keychain::KeychainUnavailable`]) is propagated so logout never reports success while a fallback
/// legacy secret remains readable.
pub fn delete_credentials(profile: &str, credential_types: &[&str]) -> anyhow::Result<()> {
    delete_credentials_at(&AppConfig::config_path(), profile, credential_types)
}

/// [`delete_credentials`] for the config file at `config_path`.
pub fn delete_credentials_at(
    config_path: &Path,
    profile: &str,
    credential_types: &[&str],
) -> anyhow::Result<()> {
    if credential_types.is_empty() {
        return Ok(());
    }
    let keys: Vec<String> = credential_types
        .iter()
        .map(|cred_type| format!("{profile}:{cred_type}"))
        .collect();
    let mode = vault::resolve_mode_from_config_path(config_path)?.mode;

    if mode.uses_vault() {
        let config_dir = normalized_parent_dir(config_path);
        let vault_result = vault::delete_entries(mode, config_dir, &keys);
        let mut legacy_error: Option<anyhow::Error> = None;

        if uses_legacy_fallback(mode, config_dir) {
            for key in &keys {
                if let Err(error) = keychain::delete_password(SERVICE_NAME, key) {
                    // No secure storage on this host: no legacy secret can be
                    // read either, so there is nothing to keep from resurfacing.
                    if keychain::is_unavailable(&error) {
                        tracing::debug!(
                            entry = %key,
                            %error,
                            "No platform keychain; skipping legacy credential cleanup"
                        );
                        continue;
                    }
                    tracing::warn!(
                        entry = %key,
                        %error,
                        "Failed to delete legacy keychain credential"
                    );
                    if legacy_error.is_none() {
                        legacy_error = Some(error);
                    }
                }
            }
        }

        vault_result?;
        if let Some(error) = legacy_error {
            return Err(error);
        }
        Ok(())
    } else {
        for key in &keys {
            match keychain::delete_password(SERVICE_NAME, key) {
                Ok(()) => {
                    tracing::debug!(entry = %key, "Deleted credential from legacy keychain");
                }
                Err(error) => {
                    tracing::warn!(entry = %key, %error, "Failed to delete credential from keychain");
                    return Err(error);
                }
            }
        }
        Ok(())
    }
}

/// Delete all known credential types for `profile` (used by `profile remove`).
pub fn delete_profile_credentials(profile: &str) -> anyhow::Result<()> {
    delete_profile_credentials_at(&AppConfig::config_path(), profile)
}

/// [`delete_profile_credentials`] for the config file at `config_path`.
pub fn delete_profile_credentials_at(config_path: &Path, profile: &str) -> anyhow::Result<()> {
    delete_credentials_at(config_path, profile, ALL_CREDENTIAL_TYPES)
}

/// Check if a credential exists (in the active store or environment), propagating
/// configuration and unreadable-vault errors instead of hiding them as `false`.
pub fn check_credential_present(profile: &str, credential_type: &str) -> anyhow::Result<bool> {
    Ok(get_credential(profile, credential_type)?.is_some())
}

/// Check if a credential exists (in the active store or environment).
pub fn has_credential(profile: &str, credential_type: &str) -> bool {
    matches!(get_credential(profile, credential_type), Ok(Some(_)))
}

/// Return the list of credential types required for the given profile.
pub fn credential_types_for_profile(
    profile: &crate::config::profile::Profile,
) -> Vec<&'static str> {
    use crate::config::profile::{AuthMethod, OAuthGrantType};
    match &profile.auth_method {
        AuthMethod::Basic => vec!["password"],
        AuthMethod::ApiKey => vec!["api_token"],
        AuthMethod::Oauth2 => {
            let grant_type = profile
                .oauth_grant_type
                .as_ref()
                .cloned()
                .unwrap_or(OAuthGrantType::ClientCredentials);
            match grant_type {
                OAuthGrantType::Password => vec!["client_secret", "password"],
                OAuthGrantType::AuthorizationCode => vec!["oauth_token"],
                OAuthGrantType::ClientCredentials => vec!["client_secret"],
            }
        }
        AuthMethod::Mtls => vec!["cert_passphrase"],
        AuthMethod::NativeSession => vec!["native_session"],
        // Browser session tokens are supplied at runtime via SNOW_SESSION_COOKIE.
        AuthMethod::BrowserSession => vec![],
    }
}

/// Return the primary credential type expected for a given auth method.
pub fn credential_type_for_auth(auth_method: &crate::config::profile::AuthMethod) -> &'static str {
    match auth_method {
        crate::config::profile::AuthMethod::Basic => "password",
        crate::config::profile::AuthMethod::NativeSession => "native_session",
        crate::config::profile::AuthMethod::Oauth2 => "client_secret",
        crate::config::profile::AuthMethod::ApiKey => "api_token",
        crate::config::profile::AuthMethod::Mtls => "cert_passphrase",
        crate::config::profile::AuthMethod::BrowserSession => "session_cookie",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_env_var_mapping() {
        assert_eq!(env_var_for("password"), Some("SNOW_CLI_PASSWORD"));
        assert_eq!(env_var_for("api_token"), Some("SNOW_CLI_API_TOKEN"));
        assert_eq!(env_var_for("client_secret"), Some("SNOW_CLI_CLIENT_SECRET"));
        assert_eq!(env_var_for("oauth_token"), Some("SNOW_CLI_OAUTH_TOKEN"));
        assert_eq!(env_var_for("session_cookie"), Some("SNOW_SESSION_COOKIE"));
        assert_eq!(env_var_for("unknown"), None);
        assert_eq!(
            scoped_env_var_name("prod-eu", "password").as_deref(),
            Some("SNOW_CLI_PROFILE_PROD_EU_PASSWORD")
        );
    }

    #[test]
    fn test_credential_type_for_auth() {
        use crate::config::profile::AuthMethod;
        assert_eq!(credential_type_for_auth(&AuthMethod::Basic), "password");
        assert_eq!(
            credential_type_for_auth(&AuthMethod::Oauth2),
            "client_secret"
        );
        assert_eq!(credential_type_for_auth(&AuthMethod::ApiKey), "api_token");
    }
}
