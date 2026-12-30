use super::*;
use crate::config::error::ConfigError;
use crate::config::profile::program_name;

#[derive(Debug, serde::Serialize)]
pub(super) struct ProfileMatch {
    name: String,
    instance: String,
    auth_method: AuthMethod,
    default: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct InstanceSelector {
    host: String,
    service_now_instance: Option<String>,
}

/// `profile init` — Create initial config with a default profile.
///
/// If flags are provided (--instance, --auth-method, etc.), runs non-interactively.
/// Otherwise, returns an error with guidance on required flags (no interactive
/// prompts since this CLI is designed for both humans and coding agents).
#[cfg(test)]
pub(super) async fn handle_init(
    config_path: &Path,
    instance: Option<String>,
    auth_method: Option<CliAuthMethod>,
    username: Option<String>,
    oauth_grant_type: Option<CliOAuthGrantType>,
    name: String,
) -> anyhow::Result<serde_json::Value> {
    handle_init_with_oauth_options(
        config_path,
        instance,
        auth_method,
        username,
        None,
        oauth_grant_type,
        None,
        None,
        None,
        None,
        name,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_init_with_oauth_options(
    config_path: &Path,
    instance: Option<String>,
    auth_method: Option<CliAuthMethod>,
    username: Option<String>,
    client_id: Option<String>,
    oauth_grant_type: Option<CliOAuthGrantType>,
    oauth_scope: Option<String>,
    oauth_redirect_host: Option<String>,
    oauth_redirect_port: Option<u16>,
    oauth_redirect_path: Option<String>,
    name: String,
) -> anyhow::Result<serde_json::Value> {
    validate_profile_name(&name)?;
    if config_path.exists() {
        anyhow::bail!(
            "Configuration already exists at {}. Use `snow-cli profile add <name>` to create another profile or `snow-cli profile edit <name>` to modify one.",
            config_path.display()
        );
    }

    let instance = instance.ok_or_else(|| {
        anyhow::anyhow!(
            "Instance URL is required. Use: snow-cli profile add default --instance https://mycompany.service-now.com --auth-method basic --username admin"
        )
    })?;
    let instance = validate_instance_url(&instance)?;
    if let Some(host) = oauth_redirect_host.as_deref() {
        validate_oauth_redirect_host(host)?;
    }

    let auth = auth_method
        .map(|a| to_auth_method(&a))
        .unwrap_or(AuthMethod::Basic);

    let profile = Profile {
        instance: instance.clone(),
        auth_method: auth,
        username,
        client_id,
        oauth_grant_type: oauth_grant_type.map(|g| to_oauth_grant_type(&g)),
        oauth_scope,
        oauth_redirect_host,
        oauth_redirect_port,
        oauth_redirect_path,
        cert_path: None,
        key_path: None,
        sso_login_url: None,
        require_bound_credentials: true,
    };

    let mut config = AppConfig {
        default_profile: name.clone(),
        ..AppConfig::default()
    };
    config.profiles.insert(name.clone(), profile);
    config.save_to(config_path)?;

    tracing::info!("Created config at {}", config_path.display());

    let result = serde_json::json!({
        "status": "created",
        "config_path": config_path.display().to_string(),
        "profile": name,
        "instance": instance,
    });
    Ok(result)
}

/// `profile set <name>` — Create or update a named profile (legacy upsert).
#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub(super) async fn handle_set_profile(
    config_path: &Path,
    name: String,
    instance: Option<String>,
    auth_method: Option<CliAuthMethod>,
    username: Option<String>,
    client_id: Option<String>,
    oauth_grant_type: Option<CliOAuthGrantType>,
    cert_path: Option<String>,
    key_path: Option<String>,
    sso_login_url: Option<String>,
) -> anyhow::Result<serde_json::Value> {
    handle_set_profile_with_oauth_options(
        config_path,
        name,
        instance,
        auth_method,
        username,
        client_id,
        oauth_grant_type,
        None,
        None,
        None,
        None,
        cert_path,
        key_path,
        sso_login_url,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_add_profile_with_oauth_options(
    config_path: &Path,
    name: String,
    instance: Option<String>,
    auth_method: Option<CliAuthMethod>,
    username: Option<String>,
    client_id: Option<String>,
    oauth_grant_type: Option<CliOAuthGrantType>,
    oauth_scope: Option<String>,
    oauth_redirect_host: Option<String>,
    oauth_redirect_port: Option<u16>,
    oauth_redirect_path: Option<String>,
    cert_path: Option<String>,
    key_path: Option<String>,
    sso_login_url: Option<String>,
) -> anyhow::Result<serde_json::Value> {
    validate_profile_name(&name)?;
    let config = AppConfig::load_from(config_path)?;
    if config.profiles.contains_key(&name) {
        anyhow::bail!(
            "Profile '{}' already exists. Use `snow-cli profile edit {}` to update it.",
            name,
            name
        );
    }

    handle_set_profile_with_oauth_options(
        config_path,
        name,
        instance,
        auth_method,
        username,
        client_id,
        oauth_grant_type,
        oauth_scope,
        oauth_redirect_host,
        oauth_redirect_port,
        oauth_redirect_path,
        cert_path,
        key_path,
        sso_login_url,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_edit_profile_with_oauth_options(
    config_path: &Path,
    name: String,
    instance: Option<String>,
    auth_method: Option<CliAuthMethod>,
    username: Option<String>,
    client_id: Option<String>,
    oauth_grant_type: Option<CliOAuthGrantType>,
    oauth_scope: Option<String>,
    oauth_redirect_host: Option<String>,
    oauth_redirect_port: Option<u16>,
    oauth_redirect_path: Option<String>,
    cert_path: Option<String>,
    key_path: Option<String>,
    sso_login_url: Option<String>,
) -> anyhow::Result<serde_json::Value> {
    let config = AppConfig::load_from(config_path)?;
    if !config.profiles.contains_key(&name) {
        return Err(ConfigError::new(
            "PROFILE_NOT_FOUND",
            format!(
                "{}. Use `snow-cli profile add {} --instance <url>` to create it.",
                config.profile_not_found_message(&name),
                name
            ),
        )
        .into());
    }

    handle_set_profile_with_oauth_options(
        config_path,
        name,
        instance,
        auth_method,
        username,
        client_id,
        oauth_grant_type,
        oauth_scope,
        oauth_redirect_host,
        oauth_redirect_port,
        oauth_redirect_path,
        cert_path,
        key_path,
        sso_login_url,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_set_profile_with_oauth_options(
    config_path: &Path,
    name: String,
    instance: Option<String>,
    auth_method: Option<CliAuthMethod>,
    username: Option<String>,
    client_id: Option<String>,
    oauth_grant_type: Option<CliOAuthGrantType>,
    oauth_scope: Option<String>,
    oauth_redirect_host: Option<String>,
    oauth_redirect_port: Option<u16>,
    oauth_redirect_path: Option<String>,
    cert_path: Option<String>,
    key_path: Option<String>,
    sso_login_url: Option<String>,
) -> anyhow::Result<serde_json::Value> {
    validate_profile_name(&name)?;
    let mut config = AppConfig::load_from(config_path)?;
    let instance = instance
        .map(|value| validate_instance_url(&value))
        .transpose()?;
    if let Some(host) = oauth_redirect_host.as_deref() {
        validate_oauth_redirect_host(host)?;
    }

    let (profile, credentials_need_clearing) = if let Some(existing) = config.profiles.get(&name) {
        let next_instance = instance.unwrap_or_else(|| existing.instance.clone());
        let next_auth_method = auth_method
            .map(|a| to_auth_method(&a))
            .unwrap_or_else(|| existing.auth_method.clone());
        let origin_changed = !same_instance_origin(&existing.instance, &next_instance);
        let auth_changed = existing.auth_method != next_auth_method;
        // Update existing profile — merge provided fields
        let updated = Profile {
            instance: next_instance,
            auth_method: next_auth_method,
            username: username.or_else(|| existing.username.clone()),
            client_id: client_id.or_else(|| existing.client_id.clone()),
            oauth_grant_type: oauth_grant_type
                .as_ref()
                .map(to_oauth_grant_type)
                .or_else(|| existing.oauth_grant_type.clone()),
            oauth_scope: oauth_scope.or_else(|| existing.oauth_scope.clone()),
            oauth_redirect_host: oauth_redirect_host
                .or_else(|| existing.oauth_redirect_host.clone()),
            oauth_redirect_port: oauth_redirect_port.or(existing.oauth_redirect_port),
            oauth_redirect_path: oauth_redirect_path
                .or_else(|| existing.oauth_redirect_path.clone()),
            cert_path: cert_path
                .map(PathBuf::from)
                .or_else(|| existing.cert_path.clone()),
            key_path: key_path
                .map(PathBuf::from)
                .or_else(|| existing.key_path.clone()),
            sso_login_url: sso_login_url.or_else(|| existing.sso_login_url.clone()),
            // Clearing only reaches the active credential store, so a secret
            // left in another one must not follow the profile to a new origin.
            require_bound_credentials: existing.require_bound_credentials || origin_changed,
        };
        (updated, origin_changed || auth_changed)
    } else {
        // New profile — instance is required
        let instance = instance.ok_or_else(|| {
            anyhow::anyhow!(
                "Instance URL is required when creating a new profile. Use: --instance https://mycompany.service-now.com"
            )
        })?;

        let created = Profile {
            instance,
            auth_method: auth_method
                .map(|a| to_auth_method(&a))
                .unwrap_or(AuthMethod::Basic),
            username,
            client_id,
            oauth_grant_type: oauth_grant_type.map(|g| to_oauth_grant_type(&g)),
            oauth_scope,
            oauth_redirect_host,
            oauth_redirect_port,
            oauth_redirect_path,
            cert_path: cert_path.map(PathBuf::from),
            key_path: key_path.map(PathBuf::from),
            sso_login_url,
            require_bound_credentials: true,
        };
        (created, false)
    };

    let is_update = config.profiles.contains_key(&name);
    config.profiles.insert(name.clone(), profile);

    // If this is the first profile and no default is set, make it the default
    if config.default_profile.is_empty() || config.profiles.len() == 1 {
        config.default_profile = name.clone();
    }

    // Clear the old credentials before saving a new instance origin or auth
    // method. Saving first and failing to clear (a locked vault file, an
    // unavailable keychain) would send the old secret to the new instance.
    if credentials_need_clearing
        && let Err(error) = credentials::delete_profile_credentials_at(config_path, &name)
    {
        tracing::warn!(
            profile = %name,
            %error,
            "Profile not changed: its stored credentials could not be cleared before changing the instance or auth method"
        );
        return Err(error);
    }

    config.save_to(config_path)?;
    let credentials_cleared = credentials_need_clearing;

    let action = if is_update { "updated" } else { "created" };
    tracing::info!("Profile '{}' {}", name, action);

    let mut result = serde_json::json!({
        "status": action,
        "profile": name,
    });
    if credentials_cleared {
        result["credentials_cleared"] = serde_json::Value::Bool(true);
    }
    Ok(result)
}

fn same_instance_origin(left: &str, right: &str) -> bool {
    match (url::Url::parse(left), url::Url::parse(right)) {
        (Ok(a), Ok(b)) => a.origin() == b.origin(),
        _ => left == right,
    }
}

/// `profile list` — List all configured profiles.
pub(super) async fn handle_list_profiles(
    config_path: &Path,
    output_format: &OutputFormat,
) -> anyhow::Result<()> {
    let config = AppConfig::load_from(config_path)?;

    if config.profiles.is_empty() {
        return Err(ConfigError::new(
            "CONFIG_NOT_FOUND",
            "No profiles configured. Run `snow-cli profile add default --instance <url>` to get started.",
        )
        .into());
    }

    let mut names: Vec<&String> = config.profiles.keys().collect();
    names.sort();

    if matches!(output_format, OutputFormat::Csv) {
        let mut writer = csv::Writer::from_writer(std::io::stdout());
        writer.write_record(["name", "instance", "auth_method", "default"])?;
        for name in names {
            let profile = &config.profiles[name];
            let auth_str = serde_json::to_string(&profile.auth_method)?;
            let is_default = if name == &config.default_profile {
                "true"
            } else {
                "false"
            };
            writer.write_record([
                name.as_str(),
                &profile.instance,
                auth_str.trim_matches('"'),
                is_default,
            ])?;
        }
        writer.flush()?;
        return Ok(());
    }

    let profiles: Vec<serde_json::Value> = names
        .into_iter()
        .map(|name| {
            let profile = &config.profiles[name];
            serde_json::json!({
                "name": name,
                "instance": profile.instance,
                "auth_method": profile.auth_method,
                "default": name == &config.default_profile,
            })
        })
        .collect();
    output::print_output(&profiles, output_format)
}

pub(super) async fn handle_find_profile(
    config_path: &Path,
    output_format: &OutputFormat,
    instance: String,
) -> anyhow::Result<()> {
    let config = AppConfig::load_from(config_path)?;

    if config.profiles.is_empty() {
        return Err(ConfigError::new(
            "CONFIG_NOT_FOUND",
            "No profiles configured. Run `snow-cli profile add default --instance <url>` to get started.",
        )
        .into());
    }

    let selector = normalize_instance_selector(&instance)?;
    let mut matches: Vec<ProfileMatch> = config
        .profiles
        .iter()
        .filter(|(_, profile)| profile_matches_instance(&profile.instance, &selector))
        .map(|(name, profile)| ProfileMatch {
            name: name.clone(),
            instance: profile.instance.clone(),
            auth_method: profile.auth_method.clone(),
            default: name == &config.default_profile,
        })
        .collect();
    matches.sort_by(|a, b| a.name.cmp(&b.name));

    if matches.is_empty() {
        let bin = program_name();
        return Err(ConfigError::new(
            "PROFILE_NOT_FOUND",
            format!(
                "No profile found for instance '{}'. Run `{bin} profile list` or `{bin} profile sdk list` to see available profiles.",
                selector.host
            ),
        )
        .into());
    }

    output::print_list(&matches, output_format)
}

pub(super) fn normalize_instance_selector(input: &str) -> anyhow::Result<InstanceSelector> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(ConfigError::new("INVALID_INSTANCE", "Instance must not be empty.").into());
    }

    let url_candidate = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };

    // Never echo arbitrary raw input in errors in case it contains credentials or queries.
    let url = url::Url::parse(&url_candidate).map_err(|_| {
        ConfigError::new(
            "INVALID_INSTANCE",
            "Invalid instance. Use an instance name, host, or URL.",
        )
    })?;
    let host = url
        .host_str()
        .ok_or_else(|| ConfigError::new("INVALID_INSTANCE", "Invalid instance: missing host."))?
        .trim_end_matches('.')
        .to_ascii_lowercase();

    Ok(InstanceSelector {
        service_now_instance: service_now_instance_name(&host),
        host,
    })
}

pub(super) fn service_now_instance_name(host: &str) -> Option<String> {
    if !host.contains('.') {
        return Some(host.to_string());
    }

    host.strip_suffix(".service-now.com")
        .and_then(|without_suffix| without_suffix.split('.').next())
        .filter(|name| !name.is_empty())
        .map(ToString::to_string)
}

pub(super) fn profile_matches_instance(
    profile_instance: &str,
    selector: &InstanceSelector,
) -> bool {
    let Ok(profile_selector) = normalize_instance_selector(profile_instance) else {
        return false;
    };

    profile_selector.host == selector.host
        || match (
            profile_selector.service_now_instance.as_deref(),
            selector.service_now_instance.as_deref(),
        ) {
            (Some(profile_instance), Some(requested_instance)) => {
                profile_instance == requested_instance
            }
            _ => false,
        }
}

/// `profile default <name>` — Set the default profile.
pub(super) async fn handle_default_profile(
    config_path: &Path,
    name: String,
) -> anyhow::Result<serde_json::Value> {
    let mut config = AppConfig::load_from(config_path)?;

    if !config.profiles.contains_key(&name) {
        return Err(
            ConfigError::new("PROFILE_NOT_FOUND", config.profile_not_found_message(&name)).into(),
        );
    }

    config.default_profile = name.clone();
    config.save_to(config_path)?;

    tracing::info!("Default profile set to '{}'", name);

    let result = serde_json::json!({
        "status": "updated",
        "default_profile": name,
    });
    Ok(result)
}
/// `profile current` — Show the currently selected profile summary.
pub(super) async fn handle_current(
    config_path: &Path,
    active_profile: &str,
    output_format: &OutputFormat,
) -> anyhow::Result<()> {
    let config = AppConfig::load_from(config_path)?;
    let profile = config.active_profile(Some(active_profile));

    match output_format {
        OutputFormat::Json => {
            let output = serde_json::json!({
                "active_profile": active_profile,
                "default_profile": config.default_profile,
                "profile": profile.map(|p| serde_json::json!({
                    "name": active_profile,
                    "instance": p.instance,
                    "auth_method": p.auth_method,
                })),
            });
            output::print_output(&output, output_format)?;
        }
        OutputFormat::Csv => {
            let mut writer = csv::Writer::from_writer(std::io::stdout());
            writer.write_record(["key", "value"])?;
            writer.write_record(["active_profile", active_profile])?;
            writer.write_record(["default_profile", &config.default_profile])?;
            if let Some(p) = profile {
                writer.write_record(["instance", &p.instance])?;
                let auth_str = serde_json::to_string(&p.auth_method)?;
                writer.write_record(["auth_method", auth_str.trim_matches('"')])?;
            } else {
                writer.write_record(["profile_status", "not_found"])?;
            }
            writer.flush()?;
        }
        OutputFormat::Jsonl | OutputFormat::Toon | OutputFormat::Auto => {
            let output = serde_json::json!({
                "active_profile": active_profile,
                "default_profile": config.default_profile,
                "profile": profile.map(|p| serde_json::json!({
                    "name": active_profile,
                    "instance": p.instance,
                    "auth_method": p.auth_method,
                })),
            });
            output::print_output(&output, output_format)?;
        }
        OutputFormat::Text => {
            let output = serde_json::json!({
                "active_profile": active_profile,
                "default_profile": config.default_profile,
                "profile": profile.map(|p| serde_json::json!({
                    "name": active_profile,
                    "instance": p.instance,
                    "auth_method": p.auth_method,
                })),
            });
            output::print_output(&output, output_format)?;
        }
    }

    Ok(())
}

/// `profile show` — Show the current active configuration.
pub(super) async fn handle_show(
    config_path: &Path,
    active_profile: &str,
    output_format: &OutputFormat,
) -> anyhow::Result<()> {
    let config = AppConfig::load_from(config_path)?;

    let profile = config.active_profile(Some(active_profile));

    match output_format {
        OutputFormat::Json => {
            let output = serde_json::json!({
                "config_path": config_path.display().to_string(),
                "default_profile": config.default_profile,
                "active_profile": active_profile,
                "profile": profile,
                "total_profiles": config.profiles.len(),
            });
            output::print_output(&output, output_format)?;
        }
        OutputFormat::Csv => {
            // CSV doesn't make sense for nested config, output key-value pairs
            let mut writer = csv::Writer::from_writer(std::io::stdout());
            writer.write_record(["key", "value"])?;
            writer.write_record(["config_path", &config_path.display().to_string()])?;
            writer.write_record(["default_profile", &config.default_profile])?;
            writer.write_record(["active_profile", active_profile])?;
            if let Some(p) = profile {
                writer.write_record(["instance", &p.instance])?;
                let auth_str = serde_json::to_string(&p.auth_method)?;
                writer.write_record(["auth_method", auth_str.trim_matches('"')])?;
                if let Some(ref u) = p.username {
                    writer.write_record(["username", u])?;
                }
            } else {
                writer.write_record(["profile_status", "not_found"])?;
            }
            writer.flush()?;
        }
        OutputFormat::Jsonl | OutputFormat::Toon | OutputFormat::Auto => {
            let output = serde_json::json!({
                "config_path": config_path.display().to_string(),
                "default_profile": config.default_profile,
                "active_profile": active_profile,
                "profile": profile,
                "total_profiles": config.profiles.len(),
            });
            output::print_output(&output, output_format)?;
        }
        OutputFormat::Text => {
            let output = serde_json::json!({
                "config_path": config_path.display().to_string(),
                "default_profile": config.default_profile,
                "active_profile": active_profile,
                "profile": profile,
                "total_profiles": config.profiles.len(),
            });
            output::print_output(&output, output_format)?;
        }
    }

    Ok(())
}

/// `profile remove <name>` — Remove a named profile.
pub(super) async fn handle_delete_profile(
    config_path: &Path,
    name: String,
    yes: bool,
    new_default: Option<String>,
) -> anyhow::Result<serde_json::Value> {
    let mut config = AppConfig::load_from(config_path)?;

    if !config.profiles.contains_key(&name) {
        return Err(
            ConfigError::new("PROFILE_NOT_FOUND", config.profile_not_found_message(&name)).into(),
        );
    }

    let is_default = config.default_profile == name;
    if is_default && !yes {
        anyhow::bail!(
            "Profile '{}' is the current default. Re-run with --yes and --new-default <name>.",
            name
        );
    }

    if is_default && config.profiles.len() > 1 {
        let replacement = new_default.ok_or_else(|| {
            anyhow::anyhow!("Deleting the current default profile requires --new-default <name>.")
        })?;

        if replacement == name {
            anyhow::bail!("--new-default must be different from the profile being deleted.");
        }

        if !config.profiles.contains_key(&replacement) {
            return Err(ConfigError::new(
                "PROFILE_NOT_FOUND",
                format!("New default profile '{}' does not exist.", replacement),
            )
            .into());
        }

        config.default_profile = replacement;
    }

    config.profiles.shift_remove(&name);

    if config.profiles.is_empty() {
        config.default_profile.clear();
    }

    config.save_to(config_path)?;

    // Best-effort credential cleanup (ADR-0006) for all supported types in one
    // atomic vault update; report the outcome so leftovers are visible.
    let credentials_cleared = match credentials::delete_profile_credentials_at(config_path, &name) {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(
                profile = %name,
                %error,
                "Profile removed, but its stored credentials could not be deleted; a new profile with this name would reuse them until `auth logout` succeeds for it"
            );
            false
        }
    };

    let result = serde_json::json!({
        "status": "deleted",
        "profile": name,
        "default_profile": config.default_profile,
        "credentials_cleared": credentials_cleared,
    });
    Ok(result)
}
