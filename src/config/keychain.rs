use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

type TestStore = BTreeMap<String, BTreeMap<String, String>>;

const TEST_STORE_ENV: &str = "SNOW_CLI_TEST_KEYCHAIN_STORE";
const ALLOW_PLAINTEXT_TEST_STORE_ENV: &str = "SNOW_CLI_ALLOW_PLAINTEXT_TEST_KEYCHAIN";

/// Opt-in for unit tests that deliberately use the real OS keychain.
#[cfg(test)]
pub(crate) const REAL_KEYCHAIN_TEST_ENV: &str = "SNOW_CLI_TEST_REAL_KEYCHAIN";

/// Refuse the platform keychain in unit tests unless they opt in, so a test
/// that forgets to isolate its credential store fails instead of reading or
/// deleting the developer's real secrets.
#[cfg(test)]
fn ensure_platform_keychain_allowed() -> anyhow::Result<()> {
    if std::env::var(REAL_KEYCHAIN_TEST_ENV).as_deref() == Ok("1") {
        return Ok(());
    }
    anyhow::bail!(
        "unit tests must not use the real OS keychain: use a file or env credential store, or set {TEST_STORE_ENV} (opt in with {REAL_KEYCHAIN_TEST_ENV}=1)"
    )
}

#[cfg(not(test))]
fn ensure_platform_keychain_allowed() -> anyhow::Result<()> {
    Ok(())
}

pub fn get_password(service: &str, account: &str) -> anyhow::Result<Option<String>> {
    if let Some(path) = test_store_path()? {
        let store = load_test_store(&path)?;
        return Ok(store
            .get(service)
            .and_then(|accounts| accounts.get(account))
            .cloned());
    }

    ensure_platform_keychain_allowed()?;
    let entry = keyring::Entry::new(service, account)?;
    match entry.get_password() {
        Ok(password) => Ok(Some(password)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub fn set_password(service: &str, account: &str, value: &str) -> anyhow::Result<()> {
    if let Some(path) = test_store_path()? {
        let mut store = load_test_store(&path)?;
        store
            .entry(service.to_string())
            .or_default()
            .insert(account.to_string(), value.to_string());
        return save_test_store(&path, &store);
    }

    ensure_platform_keychain_allowed()?;
    let entry = keyring::Entry::new(service, account)?;
    entry.set_password(value)?;
    Ok(())
}

/// Read a binary secret. The plaintext test store holds text, so a test
/// secret is returned as its UTF-8 bytes.
pub fn get_secret(service: &str, account: &str) -> anyhow::Result<Option<Vec<u8>>> {
    if test_store_path()?.is_some() {
        return Ok(get_password(service, account)?.map(String::into_bytes));
    }

    ensure_platform_keychain_allowed()?;
    let entry = keyring::Entry::new(service, account)?;
    match entry.get_secret() {
        Ok(secret) => Ok(Some(secret)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// Write a binary secret. The plaintext test store only accepts UTF-8.
pub fn set_secret(service: &str, account: &str, value: &[u8]) -> anyhow::Result<()> {
    if test_store_path()?.is_some() {
        let text = std::str::from_utf8(value).map_err(|_| {
            anyhow::anyhow!("the plaintext test keychain only stores UTF-8 secrets")
        })?;
        return set_password(service, account, text);
    }

    ensure_platform_keychain_allowed()?;
    let entry = keyring::Entry::new(service, account)?;
    entry.set_secret(value)?;
    Ok(())
}

pub fn delete_password(service: &str, account: &str) -> anyhow::Result<()> {
    if let Some(path) = test_store_path()? {
        let mut store = load_test_store(&path)?;
        if let Some(accounts) = store.get_mut(service) {
            accounts.remove(account);
            if accounts.is_empty() {
                store.remove(service);
            }
        }
        return save_test_store(&path, &store);
    }

    ensure_platform_keychain_allowed()?;
    let result = keyring::Entry::new(service, account).and_then(|entry| entry.delete_credential());
    match result {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(keyring::Error::PlatformFailure(source)) => {
            Err(anyhow::Error::new(KeychainUnavailable)
                .context(format!("Platform secure storage failure: {source}")))
        }
        Err(error) => Err(error.into()),
    }
}

/// Marker for a [`delete_password`] failure where the platform's secure
/// storage itself could not be used (keyring `PlatformFailure`), such as a
/// Linux host without a Secret Service provider.
///
/// Nothing stored there is readable either, so callers that only delete to
/// keep a secret from staying readable may treat this as "nothing to delete".
/// A locked store (`NoStorageAccess`) is deliberately not covered: it can
/// unlock later and still hold the secret.
#[derive(Debug, thiserror::Error)]
#[error("platform secure storage is unavailable")]
pub struct KeychainUnavailable;

/// Whether `error` is a [`KeychainUnavailable`] failure from [`delete_password`].
pub fn is_unavailable(error: &anyhow::Error) -> bool {
    error.downcast_ref::<KeychainUnavailable>().is_some()
}

fn test_store_path() -> anyhow::Result<Option<PathBuf>> {
    let Some(path) = std::env::var(TEST_STORE_ENV).ok().map(PathBuf::from) else {
        return Ok(None);
    };

    let allowed = std::env::var(ALLOW_PLAINTEXT_TEST_STORE_ENV)
        .map(|value| {
            let normalized = value.trim().to_ascii_lowercase();
            !(normalized.is_empty() || matches!(normalized.as_str(), "0" | "false" | "off" | "no"))
        })
        .unwrap_or(false);

    if !allowed {
        anyhow::bail!(
            "{} is a plaintext test credential store and requires {}=1. Do not use it for real credentials.",
            TEST_STORE_ENV,
            ALLOW_PLAINTEXT_TEST_STORE_ENV
        );
    }

    Ok(Some(path))
}

fn load_test_store(path: &Path) -> anyhow::Result<TestStore> {
    if !path.exists() {
        return Ok(BTreeMap::new());
    }

    let contents = std::fs::read_to_string(path)?;
    if contents.trim().is_empty() {
        return Ok(BTreeMap::new());
    }

    Ok(serde_json::from_str(&contents)?)
}

fn save_test_store(path: &Path, store: &TestStore) -> anyhow::Result<()> {
    if store.is_empty() {
        if path.exists() {
            std::fs::remove_file(path)?;
        }
        return Ok(());
    }

    let contents = serde_json::to_string_pretty(store)?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("test-keychain.json");
    crate::config::encrypted_store::write_atomic(path, contents.as_bytes(), file_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_marker_survives_context_and_is_not_matched_otherwise() {
        let unavailable = anyhow::Error::new(KeychainUnavailable)
            .context("Platform secure storage failure: no Secret Service");
        assert!(is_unavailable(&unavailable));
        assert!(unavailable.to_string().contains("no Secret Service"));

        let locked: anyhow::Error = keyring::Error::NoStorageAccess("locked".into()).into();
        assert!(!is_unavailable(&locked));
    }
}
