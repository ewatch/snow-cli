# `profile`

Use `profile` to manage saved ServiceNow connection profiles.

```bash
snow-cli profile <verb> [options]
```

`config` remains available as a legacy alias for `profile`.

All `profile` subcommands also accept the global flags described in the [command overview](/commands/), although most profile-management tasks mainly use the command-specific flags below.

## What a profile stores

A profile can contain:

- the instance URL,
- the auth method,
- the username for basic auth or OAuth password grant,
- OAuth client settings,
- browser-session / SSO entry-point metadata.

The same config file also stores global settings such as the default profile and the default stdout format. Secrets are stored separately in the OS keychain.

## `profile add <name>`

Create a new named profile.

```bash
snow-cli profile add <name> [options]
```

Important options:

- `--instance <url>`: instance URL such as `https://dev.service-now.com`
- `--auth-method <basic|oauth2|api-key|browser-session>` (`saml` is accepted as a legacy alias)
- `--username <user>`: used for basic auth or OAuth password grant
- `--client-id <id>`: required for OAuth2 profiles
- `--oauth-grant-type <client-credentials|password|authorization-code>`
- `--oauth-scope <scope>`: optional for authorization-code profiles, default `useraccount`
- `--oauth-redirect-host <host>`
- `--oauth-redirect-port <port>`
- `--oauth-redirect-path <path>`
- `--sso-login-url <url>`: browser entry point for SSO/SAML login

Examples:

```bash
snow-cli profile add dev \
  --instance https://dev.service-now.com \
  --auth-method basic \
  --username admin

snow-cli profile add user-scope \
  --instance https://dev.service-now.com \
  --auth-method oauth2 \
  --client-id abc123 \
  --oauth-grant-type authorization-code \
  --oauth-scope useraccount

snow-cli profile add browser-dev \
  --instance https://dev.service-now.com \
  --auth-method browser-session \
  --sso-login-url https://dev.service-now.com/login_with_sso.do
```

Notes:

- When you create the first profile, `snow-cli` makes it the default automatically.
- If the profile already exists, use `profile edit` instead.
- For authorization-code OAuth2, see the dedicated [PKCE guide](/oauth-authorization-code-pkce/).

## `profile edit <name>`

Update an existing profile.

```bash
snow-cli profile edit <name> [options]
```

You can change only the fields you want. Omitted fields keep their existing values.

Examples:

```bash
snow-cli profile edit dev --username new-admin
snow-cli profile edit user-scope --oauth-scope "useraccount email"
snow-cli profile edit saml-dev --sso-login-url https://dev.service-now.com/login_with_sso.do
```

## `profile list`

List all configured profiles.

```bash
snow-cli profile list
```

This is useful for checking:

- profile names,
- instance URLs,
- auth methods,
- which profile is the default.

Example:

```bash
snow-cli --output csv profile list
```

## `profile find --instance <value>`

Find profiles by instance name, host, or full URL.

```bash
snow-cli profile find --instance dev123456
snow-cli profile find --instance dev123456.service-now.com
snow-cli profile find --instance https://dev123456.service-now.com
```

Use this when you know the instance but not the saved profile name.

## `profile storage`

Inspect, switch, or migrate `snow-cli`'s encrypted credential vault (`~/.servicenow/credentials.enc`).

```bash
snow-cli profile storage <status|set|migrate> [options]
```

Subcommands:

- `profile storage status`: report the active storage mode (`keyring`, `file`, `env`, or `legacy-keychain`), where it came from (`default`, `config`, or `env`), and whether `credentials.enc` / `credentials.key` exist. Never prompts the OS keychain. Allowed in `snow-cli-ro`.
- `profile storage set <mode> [--keep-old-key]`: switch `credential_store` in `config.toml` and migrate the vault key (or export vault entries back to legacy keychain items when switching to `legacy-keychain`) so existing logins keep working. When switching from `keyring` or `legacy-keychain` to `file` or `env` for the default `~/.servicenow` config, it also copies the configured profiles' legacy per-profile keychain entries into the vault (reported as `carried_from_legacy`; entries the vault already has win, and legacy entries are not deleted). With a custom `SNOW_CLI_CONFIG`, run `profile storage migrate` first instead. Removes the previous persistent key when switching between `keyring` and `file` unless `--keep-old-key` is passed; keeps the previous persistent key when switching to `env`. Refuses if `SNOW_CLI_CREDENTIAL_STORE` is set in the environment to a different mode. Full `snow-cli` only.
- `profile storage migrate [--delete-legacy] [--overwrite]`: copy legacy per-profile OS keychain entries for configured profiles into `credentials.enc`. Pass `--delete-legacy` to remove migrated legacy keychain items once the vault write succeeds (skipped entries are never deleted). Legacy entries are named only by profile, so only the default `~/.servicenow` config reads them implicitly; a custom `SNOW_CLI_CONFIG` needs this command to use them and refuses `--delete-legacy`. Full `snow-cli` only.

Examples:

```bash
snow-cli profile storage status
snow-cli profile storage set file
snow-cli profile storage set keyring
snow-cli profile storage migrate --delete-legacy
```

## `profile sdk`

Interoperate with ServiceNow `now-sdk` aliases.

```bash
snow-cli profile sdk <verb> [options]
```

Subcommands:

- `profile sdk list`: list saved `now-sdk` aliases
- `profile sdk import`: copy one or more `now-sdk` aliases into `snow-cli`
- `profile sdk export`: export a `snow-cli` profile into the `now-sdk` alias store

Examples:

```bash
snow-cli profile sdk list
snow-cli profile sdk import --alias dev
snow-cli profile sdk import --all
snow-cli profile sdk export prod --alias prod-sdk
```

Important options:

- `profile sdk import --alias <name>`: import one alias
- `profile sdk import --all`: import every alias
- `profile sdk import --set-default`: set the imported profile as the `snow-cli` default when importing a single alias
- `profile sdk export <profile> --alias <name>`: change the destination alias name
- `profile sdk export <profile> --set-default`: make the exported alias the `now-sdk` default

Note: current interoperability is aimed at basic-auth profiles.

### Where `now-sdk` keeps its aliases

`snow-cli` reads and writes the same store `now-sdk` uses:

- **now-sdk 4.14 and later** keep aliases in an encrypted file,
  `~/.now-sdk/credentials.enc` (or the directory in `SN_SDK_CREDENTIALS_DIR`).
  The key is in the OS keychain (`ServiceNow` / `now-sdk-credentials-key`), or,
  with `SN_SDK_KEY_SOURCE=env`, in `SN_SDK_ENCRYPTION_KEY`. `snow-cli` honors
  the same variables.
- **Older now-sdk versions** keep all aliases in one keychain entry
  (`ServiceNow` / `now-sdk`). `snow-cli` uses it only when no encrypted file or
  key exists. now-sdk 4.14 moves it into the encrypted file the next time it
  runs and leaves the old entry for older versions.

If the encrypted file exists but its key is missing, or the key does not
decrypt it, `snow-cli` stops with `NOW_SDK_CREDENTIALS_UNREADABLE` and leaves
the file unchanged. Fix the key with `now-sdk`; `snow-cli` never resets it.

## `profile default <name>`

Set the profile used when `--profile` is not provided.

```bash
snow-cli profile default dev
```

This updates the `default_profile` entry in the config file.

## `profile current`

Show a small summary of the active profile.

```bash
snow-cli profile current
```

This is the quickest way to confirm which profile the CLI will use right now.

## `profile show`

Show the active profile configuration in more detail.

```bash
snow-cli profile show
```

Compared with `profile current`, this also includes the config path and profile details.

## `profile output [format]`

Show or set the global default output format used when `--output` is not passed.

```bash
snow-cli profile output json
snow-cli profile output
snow-cli profile output --reset
```

Supported persisted formats are `json`, `csv`, `jsonl`, `toon`, `text`, and `auto`.
Pass `auto` in place of `json` to make token-efficient automatic selection the
default.
`auto` chooses the most compact lossless representation for each payload from
JSON, JSON Lines, and TOON; it keeps JSON when formats tie. The saved setting
is used by later commands when neither `--output` nor `SNOW_CLI_OUTPUT` is set.
`--reset` clears the configured default and returns to the built-in JSON fallback.

## `profile remove <name>`

Delete a saved profile.

```bash
snow-cli profile remove <name>
```

Important options:

- `--yes`: required when deleting the current default profile
- `--new-default <name>`: required replacement default when deleting the current default profile

Example:

```bash
snow-cli profile remove old-dev
snow-cli profile remove dev --yes --new-default prod
```

When a profile is removed, `snow-cli` also deletes stored credentials for that profile on a best-effort basis.

## Related pages

- [Configuration and authentication](/configuration/)
- [`auth` command reference](/commands/auth/)
- [OAuth authorization code with PKCE](/oauth-authorization-code-pkce/)
