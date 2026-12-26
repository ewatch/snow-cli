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
//!
//! ## Instance Binding
//!
//! A credential is only ever returned for the instance it belongs to, so
//! pointing a profile at another host cannot redirect it:
//!
//! - Stored credentials record their origin in a companion `<entry>:origin`
//!   entry. Entries saved before origins were recorded stay usable, except for
//!   profiles with `require_bound_credentials`.
//! - Environment credentials need `SNOW_CLI_INSTANCE` (or
//!   `SNOW_CLI_PROFILE_<PROFILE>_INSTANCE`) naming the instance they are for.

use std::path::Path;

use crate::config::encrypted_store::normalized_parent_dir;
use crate::config::error::ConfigError;
use crate::config::keychain;
use crate::config::profile::{AppConfig, Profile, validate_instance_url};
use crate::config::vault::{self, CredentialStoreMode, VaultLookup};
use crate::models::secret::Secret;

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

/// Names the instance that environment credentials belong to.
pub const INSTANCE_ENV: &str = "SNOW_CLI_INSTANCE";

/// Error code for a credential that belongs to another instance, or whose
/// instance is unknown although the profile requires it.
pub const INSTANCE_MISMATCH_CODE: &str = "CREDENTIAL_INSTANCE_MISMATCH";

/// Error code for an environment credential without a declared instance.
pub const INSTANCE_REQUIRED_CODE: &str = "CREDENTIAL_INSTANCE_REQUIRED";

/// Suffix of the companion entry recording a credential's origin.
const ORIGIN_SUFFIX: &str = ":origin";

pub(crate) fn origin_entry_key(entry_key: &str) -> String {
    format!("{entry_key}{ORIGIN_SUFFIX}")
}

pub(crate) fn is_origin_entry_key(entry_key: &str) -> bool {
    entry_key.ends_with(ORIGIN_SUFFIX)
}

/// The profile a credential is looked up for and the instance it would be sent to.
#[derive(Debug, Clone)]
pub struct CredentialTarget {
    profile: String,
    instance: String,
    require_bound: bool,
}

impl CredentialTarget {
    pub fn new(profile_name: &str, profile: &Profile) -> Self {
        Self {
            profile: profile_name.to_string(),
            instance: profile.instance.clone(),
            require_bound: profile.require_bound_credentials,
        }
    }

    /// Target for a secret that carries and checks its own instance.
    pub(crate) fn self_bound(profile_name: &str, instance: &str) -> Self {
        Self {
            profile: profile_name.to_string(),
            instance: instance.to_string(),
            require_bound: true,
        }
    }

    pub fn profile_name(&self) -> &str {
        &self.profile
    }

    fn entry_key(&self, credential_type: &str) -> String {
        format!("{}:{credential_type}", self.profile)
    }

    fn origin(&self) -> anyhow::Result<String> {
        instance_origin(&self.instance)
    }

    /// Refuse a stored credential recorded for another origin, or for none
    /// when the profile requires bound credentials.
    fn check_stored(
        &self,
        credential_type: &str,
        credential: &StoredCredential,
    ) -> anyhow::Result<()> {
        let target = self.origin()?;
        let reason = match credential.origin.as_deref() {
            Some(origin) if origin == target => return Ok(()),
            Some(origin) => format!("was saved for {origin}"),
            None if !self.require_bound => return Ok(()),
            None => "does not record which instance it was saved for".to_string(),
        };
        let profile = &self.profile;
        Err(ConfigError::new(
            INSTANCE_MISMATCH_CODE,
            format!(
                "The stored {credential_type} for profile '{profile}' {reason}, but the profile points at {target}, so it was not sent. Run `snow-cli auth login --profile {profile}` to save credentials for {target}."
            ),
        )
        .into())
    }
}

/// A credential as persisted, with the origin it was saved for if recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCredential {
    pub secret: Secret,
    pub origin: Option<String>,
}

fn instance_origin(instance: &str) -> anyhow::Result<String> {
    let validated = validate_instance_url(instance)?;
    Ok(url::Url::parse(&validated)?.origin().ascii_serialization())
}

/// Read a legacy per-profile keychain entry together with its origin.
pub(crate) fn read_legacy_entry(entry_key: &str) -> anyhow::Result<Option<StoredCredential>> {
    let Some(secret) = keychain::get_password(SERVICE_NAME, entry_key)? else {
        return Ok(None);
    };
    Ok(Some(StoredCredential {
        secret: Secret::new(secret),
        origin: keychain::get_password(SERVICE_NAME, &origin_entry_key(entry_key))?,
    }))
}

/// Write a legacy per-profile keychain entry together with its origin.
///
/// The keychain has no multi-entry transaction. When the origin changes, the
/// old secret is deleted first so an interruption can lose a login but never
/// leave the old secret bound to the new origin.
pub(crate) fn write_legacy_entry(
    entry_key: &str,
    credential: &StoredCredential,
) -> anyhow::Result<()> {
    let origin_key = origin_entry_key(entry_key);
    if keychain::get_password(SERVICE_NAME, &origin_key)? != credential.origin {
        keychain::delete_password(SERVICE_NAME, entry_key)?;
        match credential.origin.as_deref() {
            Some(origin) => keychain::set_password(SERVICE_NAME, &origin_key, origin)?,
            None => keychain::delete_password(SERVICE_NAME, &origin_key)?,
        }
    }
    keychain::set_password(SERVICE_NAME, entry_key, credential.secret.expose_secret())
}

/// Delete a legacy per-profile keychain entry, then its origin.
pub(crate) fn delete_legacy_entry(entry_key: &str) -> anyhow::Result<()> {
    keychain::delete_password(SERVICE_NAME, entry_key)?;
    keychain::delete_password(SERVICE_NAME, &origin_entry_key(entry_key))
}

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
    scoped_env_name(profile, env_var_suffix_for(credential_type)?)
}

fn scoped_env_name(profile: &str, suffix: &str) -> Option<String> {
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

/// Read a credential from the environment.
///
/// A credential that is set but not declared for the target's instance is an
/// error rather than `None`, so the cause is visible.
pub(crate) fn env_fallback(
    target: &CredentialTarget,
    credential_type: &str,
) -> anyhow::Result<Option<String>> {
    let Some(secret) = read_env_credential(&target.profile, credential_type) else {
        return Ok(None);
    };
    check_env_instance(target, credential_type)?;
    Ok(Some(secret))
}

fn check_env_instance(target: &CredentialTarget, credential_type: &str) -> anyhow::Result<()> {
    let origin = target.origin()?;
    let scoped = scoped_env_name(&target.profile, "INSTANCE")
        .and_then(|name| read_non_empty_env(&name).map(|value| (name, value)));
    let declared = scoped
        .or_else(|| read_non_empty_env(INSTANCE_ENV).map(|value| (INSTANCE_ENV.into(), value)));
    let Some((name, value)) = declared else {
        return Err(ConfigError::new(
            INSTANCE_REQUIRED_CODE,
            format!(
                "The {credential_type} from the environment was not sent because its instance is not declared. Set {INSTANCE_ENV} to the instance it belongs to; profile '{}' points at {origin}.",
                target.profile
            ),
        )
        .into());
    };
    let declared_origin = instance_origin(&value).map_err(|error| {
        ConfigError::new("INVALID_INSTANCE", format!("{name} is not usable: {error}"))
    })?;
    if declared_origin != origin {
        return Err(ConfigError::new(
            INSTANCE_MISMATCH_CODE,
            format!(
                "The {credential_type} from the environment belongs to {declared_origin} ({name}), but profile '{}' points at {origin}, so it was not sent.",
                target.profile
            ),
        )
        .into());
    }
    Ok(())
}

fn read_env_credential(profile: &str, credential_type: &str) -> Option<String> {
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
pub fn store_credential(
    target: &CredentialTarget,
    credential_type: &str,
    value: &str,
) -> anyhow::Result<()> {
    store_credential_at(&AppConfig::config_path(), target, credential_type, value)
}

/// [`store_credential`] for the config file at `config_path`.
pub fn store_credential_at(
    config_path: &Path,
    target: &CredentialTarget,
    credential_type: &str,
    value: &str,
) -> anyhow::Result<()> {
    let credential = StoredCredential {
        secret: Secret::new(value.to_string()),
        origin: Some(target.origin()?),
    };
    write_stored_credential(config_path, &target.entry_key(credential_type), credential)
}

fn write_stored_credential(
    config_path: &Path,
    key: &str,
    credential: StoredCredential,
) -> anyhow::Result<()> {
    let mode = vault::resolve_mode_from_config_path(config_path)?.mode;

    if mode.uses_vault() {
        let config_dir = normalized_parent_dir(config_path);
        match vault::set_entry(mode, config_dir, key, credential) {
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
        match write_legacy_entry(key, &credential) {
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
///
/// A stored credential that does not belong to the target's instance is
/// skipped; its error is returned unless another source has a matching one.
pub fn get_credential(
    target: &CredentialTarget,
    credential_type: &str,
) -> anyhow::Result<Option<String>> {
    get_credential_at(&AppConfig::config_path(), target, credential_type)
}

/// [`get_credential`] for the config file at `config_path`.
pub fn get_credential_at(
    config_path: &Path,
    target: &CredentialTarget,
    credential_type: &str,
) -> anyhow::Result<Option<String>> {
    let key = target.entry_key(credential_type);
    let mode = vault::resolve_mode_from_config_path(config_path)?.mode;
    let mut store_error: Option<anyhow::Error> = None;

    if mode.uses_vault() {
        let config_dir = normalized_parent_dir(config_path);
        match vault::get_entry(mode, config_dir, &key) {
            Ok(VaultLookup::Found(credential)) => {
                match target.check_stored(credential_type, &credential) {
                    Ok(()) => {
                        tracing::debug!(
                            mode = mode.as_str(),
                            entry = %key,
                            "Retrieved credential from vault"
                        );
                        return Ok(Some(credential.secret.expose_secret().clone()));
                    }
                    Err(error) => store_error = Some(error),
                }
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
            match read_bound_legacy_entry(target, credential_type, &key) {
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
        match read_bound_legacy_entry(target, credential_type, &key) {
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

    if let Some(secret) = env_fallback(target, credential_type)? {
        return Ok(Some(secret));
    }

    if let Some(error) = store_error {
        return Err(error);
    }

    Ok(None)
}

fn read_bound_legacy_entry(
    target: &CredentialTarget,
    credential_type: &str,
    key: &str,
) -> anyhow::Result<Option<String>> {
    let Some(credential) = read_legacy_entry(key)? else {
        return Ok(None);
    };
    target.check_stored(credential_type, &credential)?;
    Ok(Some(credential.secret.expose_secret().clone()))
}

/// Retrieve a credential directly from the backing store without env fallback
/// or instance check, for rollback and for secrets that check their own instance.
pub fn snapshot_stored_credential(
    profile: &str,
    credential_type: &str,
) -> anyhow::Result<Option<StoredCredential>> {
    snapshot_stored_credential_at(&AppConfig::config_path(), profile, credential_type)
}

/// [`snapshot_stored_credential`] for the config file at `config_path`.
pub fn snapshot_stored_credential_at(
    config_path: &Path,
    profile: &str,
    credential_type: &str,
) -> anyhow::Result<Option<StoredCredential>> {
    let key = format!("{profile}:{credential_type}");
    let mode = vault::resolve_mode_from_config_path(config_path)?.mode;

    if mode.uses_vault() {
        let config_dir = normalized_parent_dir(config_path);
        match vault::get_entry(mode, config_dir, &key)? {
            VaultLookup::Found(credential) => Ok(Some(credential)),
            VaultLookup::Missing => {
                if uses_legacy_fallback(mode, config_dir) {
                    read_legacy_entry(&key)
                } else {
                    Ok(None)
                }
            }
        }
    } else {
        read_legacy_entry(&key)
    }
}

/// Restore a raw stored credential value without consulting env vars.
pub fn restore_stored_credential(
    profile: &str,
    credential_type: &str,
    value: Option<StoredCredential>,
) -> anyhow::Result<()> {
    restore_stored_credential_at(&AppConfig::config_path(), profile, credential_type, value)
}

/// [`restore_stored_credential`] for the config file at `config_path`.
pub fn restore_stored_credential_at(
    config_path: &Path,
    profile: &str,
    credential_type: &str,
    value: Option<StoredCredential>,
) -> anyhow::Result<()> {
    match value {
        Some(credential) => write_stored_credential(
            config_path,
            &format!("{profile}:{credential_type}"),
            credential,
        ),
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
                if let Err(error) = delete_legacy_entry(key) {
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
            match delete_legacy_entry(key) {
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
pub fn check_credential_present(
    target: &CredentialTarget,
    credential_type: &str,
) -> anyhow::Result<bool> {
    Ok(get_credential(target, credential_type)?.is_some())
}

/// Check if a credential exists (in the active store or environment).
pub fn has_credential(target: &CredentialTarget, credential_type: &str) -> bool {
    matches!(get_credential(target, credential_type), Ok(Some(_)))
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
