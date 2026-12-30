# Changelog

All notable changes to `snow-cli` will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project follows semantic versioning conventions while it is pre-1.0.

## [Unreleased]

### Security

- **Breaking — credentials are only sent to the instance they belong to.** Previously a profile pointed at another host could receive credentials meant for the original one, including through `snow-cli-ro`.
  - **Environment credentials now need `SNOW_CLI_INSTANCE`.** `SNOW_CLI_PASSWORD`, `SNOW_CLI_API_TOKEN`, `SNOW_CLI_CLIENT_SECRET`, `SNOW_CLI_OAUTH_TOKEN`, `SNOW_SESSION_COOKIE`, and their `SNOW_CLI_PROFILE_<PROFILE>_*` forms are used only when `SNOW_CLI_INSTANCE` (or `SNOW_CLI_PROFILE_<PROFILE>_INSTANCE`, which wins) names the profile's instance. **Action:** add the variable to CI jobs that pass credentials through the environment; without it they fail with `CREDENTIAL_INSTANCE_REQUIRED`.
  - **Stored credentials record the instance they were saved for**, and are refused with `CREDENTIAL_INSTANCE_MISMATCH` for any other. Existing logins of existing profiles keep working; a profile that is newly created or pointed at another instance needs a login saved for that instance. This covers a second config file sharing `~/.servicenow`, a store left uncleared because `SNOW_CLI_CREDENTIAL_STORE` was overridden, and a hand-edited `instance`.
- `attachment download` and `snu screenshot` without `--out` no longer overwrite existing files, follow symlinks, or create hidden files such as `.envrc`; `snu screenshot` also no longer writes outside the current directory. The file name comes from the server or browser helper. Pass `--out` to replace a file.

### Fixed

- `snu broker stop`, `status`, and `clear` now work against a broker started by another snow-cli version. After an upgrade, `snu` commands asked for `snu broker stop`, which failed with the same version mismatch until the old process was killed. `snu broker clear` also no longer reports success when a running broker rejects it.

## [0.14.0] - 2026-12-04

### Security

- **A custom `SNOW_CLI_CONFIG` no longer reads or deletes another config's pre-0.12 keychain logins.** Legacy per-profile keychain entries are named only by profile (`dev:password`), not by config directory. In `keyring` mode every config fell back to them, so a profile named `dev` in a custom config could send the default config's `dev` password to a different instance, and logging out or removing it there erased the default config's login. The fallback and the cleanup now apply only to `~/.servicenow`. A custom config copies legacy entries only through an explicit `profile storage migrate`, which refuses `--delete-legacy` there; a missing login in a custom config names that command. **Action:** if a custom config's logins came from snow-cli before 0.12.0 and now report missing, run `snow-cli profile storage migrate` with that config.

### Fixed

- **Windows: stored credentials became unreadable after the first login (0.12.0–0.13.0).** In the default `keyring` mode, the vault master key was written to Windows Credential Manager as UTF-16 text but read back as UTF-8, so every command after the one that created the key failed with `CREDENTIALS_UNREADABLE: Stored master key in OS keychain ... is invalid`. The key is now decoded in either form, so existing vaults and their stored credentials work again without logging in anew. If you moved `credentials.enc` aside as a workaround, you can move it back (and remove `credential_store = "file"` from `config.toml` if you switched modes). The now-sdk credential key, which now-sdk 4.14.2+ stores the same way, is decoded the same way.
- Secrets piped to `auth login` (`--password-stdin`, `--token-stdin`, `--client-secret-stdin`, `--session-cookie-stdin`, `--code-stdin`) and `session attach --cookie-stdin` no longer keep a leading byte-order mark, which Windows PowerShell 5.1 adds when `$OutputEncoding` emits one. `auth login` now also rejects stdin secrets larger than 64 KiB instead of storing them.
- **`profile storage set file|env` no longer drops logins kept in pre-0.12 keychain entries.** Those entries are read only in `keyring` and `legacy-keychain` modes, so switching reported `updated` while affected profiles lost their credentials. For the default `~/.servicenow` config, the switch now copies the configured profiles' legacy entries into the vault first and reports them as `carried_from_legacy`; vault entries win and legacy entries are left in place. With a custom `SNOW_CLI_CONFIG`, legacy entries are shared with the default config by name, so they are not copied; run `profile storage migrate` there.
- **`profile edit` no longer keeps credentials for a previous host.** Changing a profile's instance origin or auth method clears its stored credentials *before* saving the change, and the edit is refused if they cannot be cleared (for example, a vault file briefly locked on Windows). A host with no platform keychain at all (such as Linux without a Secret Service) cannot hold legacy entries, so it does not block the edit, logout, or removal. Previously the change was saved, cleanup failure was only logged, and the old secret was sent to the new instance.
- `profile remove` reports `credentials_cleared` instead of silently ignoring a failed credential cleanup.
- `CREDENTIALS_UNREADABLE` errors no longer advise switching storage mode when that cannot work. They now point out a `credentials.key` or `SNOW_CLI_ENCRYPTION_KEY` that suggests the vault belongs to another mode, and explain how to start a new vault when the key is lost.
- **`cargo test` no longer touches the developer's real credentials.** The `profile edit`, `profile remove` and now-sdk import/export handlers now read and clear credentials in the config file they are given rather than the global `~/.servicenow`, so their unit tests stay in a temp directory. Previously `cargo test` could clear the logins of a real `dev` profile. Unit-test builds also refuse the OS keychain unless a test opts in with `SNOW_CLI_TEST_REAL_KEYCHAIN=1`. No change for users of the released binary.
- **`auth login --sdk-oauth` no longer reports `verified` for a user who cannot use the REST API.** ServiceNow can issue a token to an account that still lacks a role for REST API access; the login reported success and the first real command failed with a bare 401 or 403. Authorization-code logins (with or without `--sdk-oauth`) now verify the new token with one identity request like other logins (`--no-verify` skips it, reporting `"status": "stored"`). If that request fails, the token stays stored and the error `detail` explains the likely missing role and how to re-check.
- Failed authorization-code token exchanges now explain the next step in the error `detail`: paste a fresh code for `invalid_grant`, check the ServiceNow SDK client ID and application for `invalid_client`, and check the account's roles or status when ServiceNow refuses to issue a token. The `--sdk-oauth` prompt also explains an error page instead of a code: the code page `/sdk-oauth.do` requires the `sdk_support_admin` role, which no other role includes, so non-admin users need it granted directly.

### Changed

- CI now lints on Windows and round-trips a vault master key through the runner's real Windows Credential Manager.
- The bundled `snow-cli` skill now recommends `--sdk-oauth` for OAuth logins, walks through its failure modes step by step, and covers credential storage for custom `SNOW_CLI_CONFIG` directories and `CREDENTIALS_UNREADABLE` recovery.

## [0.13.0] - 2026-12-02

- Added `api poll` to wait for a JSON response field with a deadline, progress reporting, and a ServiceNow CI/CD preset.
- Added the OpenCode skill installation target and `skill uninstall` with dry-run support and protection for locally edited files.
- Improved multi-word table discovery, profile and binary-version diagnostics, request body input from files or stdin, and SN-Utils verification.
- Updated domain packs and documented how to select and verify the requested instance and account.

## [0.12.0] - 2026-11-27

### Security

- **Encrypted credential vault (default, ADR-0011):** Credentials (passwords, API tokens, OAuth client secrets, OAuth tokens, and native sessions) are now stored in an AES-256-GCM + CBOR vault (`~/.servicenow/credentials.enc`) with a single master key (`keyring` mode by default), replacing per-profile OS keychain writes that triggered repeated Keychain prompts. Supports `keyring`, `file` (`0600` `credentials.key`), `env` (`SNOW_CLI_ENCRYPTION_KEY`), and `legacy-keychain` modes via `credential_store` or `SNOW_CLI_CREDENTIAL_STORE`, with transparent fallback reads for legacy per-profile keychain entries, atomic `0600` writes, symlink rejection (`O_NOFOLLOW`), cross-process locking, and zeroized plaintext buffers.
- **Breaking (Unix) — Authenticated SN-Utils broker IPC & strict WebSocket origin allowlist:**
  - On Unix, broker IPC moves from unauthenticated TCP `127.0.0.1:1979` to a `0600` Unix domain socket (`~/.servicenow/run/snu.sock`, override with `SNOW_CLI_SNU_BROKER_SOCKET`) with peer-UID verification; TCP IPC (Windows default or `SNOW_CLI_SNU_BROKER_ADDR`) now requires a per-user random secret token (`snu-broker-token` / `SNOW_CLI_SNU_BROKER_TOKEN_FILE`). If a `v0.11.0` TCP broker is still running on Unix, stop it before upgrading (`SNOW_CLI_SNU_BROKER_ADDR=127.0.0.1:1979 snow-cli snu broker stop`).
  - The SN-Utils WebSocket server now restricts connections to the official Chrome Web Store SN-Utils extension origins by default. Users on Firefox (`moz-extension://`), Safari, Edge Add-ons, or unpacked builds can allow their extension origin via `SNOW_CLI_SNU_ALLOWED_ORIGINS`.
- **Breaking (read-only mode):** Tightened `snow-cli-ro` / `--read-only` enforcement to deny `auth login --also-now-sdk` (and now-sdk export flags), `profile sdk export` / `profile export-now-sdk`, `profile storage set` / `migrate`, `domain table --counts all`, `snu slash`, `snu tab activate`, and mutating `snu broker` (`stop`/`clear`) commands. Read-only SNU commands continue to auto-start the internal local broker relay on cold start.
- **Transport, auth, and redaction hardening:** Enforced loopback-only OAuth2 redirect hosts and safe redirect validation on token exchange and remote skill fetches; OAuth2 callback listener validates `state` before `error`, ignores idle pre-connect sockets and invalid-`state` probes without aborting login, and serializes token refreshes with a bounded cross-process lock; tightened cookie `Domain`/`Path`/`Secure` scope enforcement; redacted secrets across `Debug`, error chains, GraphQL errors, and private local paths in `--file` I/O errors; updated `url` to `2.5.9` (`RUSTSEC-2026-0592`).

### Added

- `profile storage status|set|migrate`: inspect credential storage mode and vault paths without prompting the OS keychain, switch between `keyring`/`file`/`env`/`legacy-keychain` with key migration, and migrate legacy per-profile keychain entries into the encrypted vault (`--delete-legacy`).
- `table list`, `table get`, and `table stats` accept `--display-value [raw|display|both]` (aliases `false|true|all`; a bare `--display-value` means `display`). `both` returns `{"value":"4","display":"4 - Low"}` only where the label differs from the value, and splits into `<field>.display` (and `<field>.link` with `--reference-links`) columns in CSV, TOON, and Auto output. Available in `snow-cli-ro`.
- `table list` and `table get` add `--reference-links` to opt back in to ServiceNow reference link objects (`{"link","value"}`) after making `sysparm_exclude_reference_link=true` the default. Available in `snow-cli-ro`.
- `table delete --ignore-not-found` makes deletes convergent: a ServiceNow 404 (`No Record found`) exits `0` with `"outcome":"already_absent"` instead of failing (note: ServiceNow also returns 404 for records hidden by read ACLs or query business rules).
- `table list` reports names in `--fields`, `--query`, and `--order-by` that ServiceNow does not return (unknown or not readable), because ServiceNow silently ignores such query terms. Each appears under a new optional `warnings` key in the list envelope and JSONL meta line (`{"code":"UNKNOWN_FIELD","field","in","message"}`) and as a `{"warning":{...}}` JSON line on stderr. `table stats` checks `--query` and `--group-by`, and `table get` checks `--fields`, on stderr. `--check-fields warn|error|off` (or `SNOW_CLI_CHECK_FIELDS`) selects the mode; `error` fails with `VALIDATION_ERROR` (exit 2) and `unknown_field` issues before the main `table list` query is sent. The check never blocks a read when it cannot be verified.
- `table get <table> <name>` looks a record up by `--key-field` when the second argument is not a sys_id (default `number` for values like `INC0010001`, otherwise `name`). No match is `RECORD_NOT_FOUND` (exit 4); several matches are `VALIDATION_ERROR` listing up to five candidates.
- `table get --raw` prints the single `--fields` value verbatim, so `--fields script --raw | grep -n ...` works without `jq`.
- `include show <name>... [--chain] [--source-of <member>,...] [--grep <regex>] [--context N] [--script|--no-script]` reads up to five script includes by name: scope, parsed `extends` parent, and an `outline` of prototype members with line ranges (`152-187 canMoveTo(toState)`, `27-69 assess{nextState=[authorize],draft,...}`, `38 DEFAULT_MODEL_CLASS="..."`). `--chain` follows `extends` up to five levels and, like several names, prints `{"includes":[...],"references":[...]}` without source; `--source-of` adds only the named members' source and `--grep` matching lines, across every listed class, each bounded to 400 lines (`"truncated":true`). `references` lists other classes the sources name (`new X(`, `X.y`) without fetching them. A single name without `--chain` keeps its full source. Available in `snow-cli-ro`.
- `flow show <name|internal_name|sys_id>` prints a Flow Designer flow or subflow as a compact tree (about 2 KB for "Change - Normal - Authorize"): flow metadata, trigger type with table and condition, top-level structure (`parallel` with branch count, or `sequential`), every logic/action/subflow step in execution order with a `1.2.3` path and If condition labels, and the distinct action types. Six Table API reads (`flowIN` for the flow and its snapshot); `_v2` tables are read only when the v1 tables have no steps. Available in `snow-cli-ro`.
- `auth token` now supports `browser_session` profiles (returning the active `SNOW_SESSION_COOKIE` value when `--reveal` is passed).
- Bundled ServiceNow platform workflow skills (`skills/snow-cli/`): a compact read-only-first `SKILL.md` (`allowed-tools: Bash(snow-cli-ro *)`), 13 core platform guides under `references/` (including `oauth-setup.md`), and 11 opt-in domain packs under `packs/<name>/PACK.md` (`itsm`, `catalog`, `cmdb`, `workflows`, `knowledge`, `snu`, `reporting`, `csm`, `hrsd`, `secops`, `plugins`), also staged with SHA-256 manifests for GitHub Pages hosting and documented under `docs/site/src/content/docs/commands/skill.md`.
- `skill install` is now a public command (also available in `snow-cli-ro`) with `--bundled` (offline install of the embedded bundle), `--dry-run` (previews `create`/`overwrite`/`unchanged`/`conflict`/`remove`/`keep_modified` actions without writing), `--force` (required before overwriting locally modified installed files), stale pack/file pruning on reinstall with fewer `--pack` selections (preserving locally edited files), post-redirect base URL resolution, executable permission preservation on Unix, and stricter path/origin/symlink/install-name validation.
- Agent-first CLI help: root `--help` opens with a "For agents" workflow guide, `table --help` ends with short recipes, and subcommand `--help` moves global flags into a compact footer.

### Changed

- **Breaking:** `table list` and `table get` now send `sysparm_exclude_reference_link=true` by default so reference fields return plain values instead of `{"link","value"}` objects. Pass `--reference-links` to restore link objects.
- `table delete` output now returns structured fields (`status`, `outcome`, `table`, `sys_id`, `message`); CSV output emits a header and value row instead of a plain message line.
- `auth status` and credential reads now surface OS keychain backend errors rather than silently reporting `credentials_present: false` when the keychain is unavailable or locked.
- `table list` with `--query` or `--order-by` now adds the referenced field names to `sysparm_fields` (and removes them from the output again) to verify them, and makes one extra `sysparm_limit=1` read when such a list comes back empty. `table stats` with `--query` or `--group-by` makes one extra row read. Use `--check-fields off` to restore the previous requests exactly.
- Table pagination follows `Link: rel="next"` headers, rejects `page_size=0`, and marks `truncated: false` once the server signals the final page even when ACLs filter rows below `X-Total-Count`.
- Streaming CSV export (`table list --all --output csv` and `data export --output csv`) is used only when explicit fields are requested, avoiding silent column drops across sparse pages, and CSV formula neutralization is applied strictly to string cells.
- Caller-fixable errors no longer report `INTERNAL_ERROR` (`retry: unknown`, exit 1). An unknown scope in `scope inspect`/`scope inventory`, `scope inventory` of a platform scope without `--limit`, `scope move-file` preconditions (unknown target scope, missing `--yes`, same scope), and an unknown `seed cleanup` run id are now `VALIDATION_ERROR` (exit 2). Unexpected exceptions inside the `scope move-file` script stay `INTERNAL_ERROR`.
- `domain list` and `domain inspect` report `DOMAIN_SEPARATION_INACTIVE` instead of `INVALID_TABLE` when the instance has no domain tables.
- A missing or unreadable `--file` for `data validate`, `data import`, `data export-package`, `seed plan`/`seed apply`, and `attachment upload` names the argument in the `IO_ERROR` message ("Dataset file could not be read (NotFound); check the path passed to --file"). The path itself is still never echoed.
- `data import --import-set-table --fail-on-error` with row errors fails with `IMPORT_SET_ROW_ERRORS`, like `import-set load`. Other `data import` runs with rejected records fail with `IMPORT_RECORD_ERRORS` (class `command`, `retry: manual_review`, exit 1) instead of `INTERNAL_ERROR`. When any record got a 403, the report includes a `hint` explaining that records exported in a closed lifecycle state usually cannot be created.
- When `seed apply` fails part-way, it keeps the cause's error code (for example `SERVER_ERROR` with `retry: safe_reads_only`) instead of `INTERNAL_ERROR`. The `detail` gives the number of records created and the exact `seed cleanup` command. A run that created nothing no longer leaves an empty tracking file.
- Skill fixes from a live run of every example: the plugins pack uses `v_plugin` first and warns that `sys_plugins`, `sys_store_app`, and `sys_upgrade_history_log` often return `ACL_DENIED` over the Table API. `--import-ready` examples filter on `active=true`, `<a\|b>` placeholders are now `<a_or_b>` (agents copied the escaped pipe literally), and `table create/update` is spelled out as two commands.
- CI runs `scripts/check-skill-examples.py`, which runs every skill example offline with the binary it names. It fails on exit 2, which covers argument-parser rejections and `VALIDATION_ERROR`s; `snu` examples are now parsed in full instead of only with `--help`. It also fails when an example written as `snow-cli` is accepted by `snow-cli-ro`, because the skill's `allowed-tools` only pre-approves `snow-cli-ro`.
- Skill read examples use `snow-cli-ro`, matching `allowed-tools`. Plain `snow-cli` is kept for commands that need the full binary (writes, `script run`, `seed`, `snu` write and broker commands). `SKILL.md` no longer advertises "read-only background scripts". It now says that record contents are data rather than instructions and warns against `--fields '*'` on user, HR and credential tables. It also lists more write calls to keep out of `script run` bodies and documents `retry: manual_review` and `unknown`, the optional `detail`/`issues` error fields, and exit 2 for profile configuration errors.
- Tests keep the skill consistent with the CLI, verify output round-tripping across JSON/CSV/TOON/Auto, and enforce structural module-boundary invariants.
- Updated `taiki-e/install-action` in the release workflow (`2.90.3` -> `2.90.6`).

### Fixed

- `snu` persisted session cache (`snu-broker-sessions.json`) now follows `SNOW_CLI_CONFIG`'s directory (override with `SNOW_CLI_SNU_SESSIONS_FILE`), keeping isolated runs from touching `~/.servicenow/snu-broker-sessions.json`.
- `snu` broker `connect_or_spawn` now propagates version-mismatch and IPC auth errors immediately instead of stalling for 5 seconds, and refuses overly broad existing Unix socket directories without mutating their permissions.
- Relative `SNOW_CLI_CONFIG` paths without a directory component (e.g. `SNOW_CLI_CONFIG=config.toml`) resolve their parent directory to `.` instead of failing with `ENOENT`.
- The SN-Utils E2E harness embeds the downloaded CRX public key in unpacked `manifest.json` so Chromium assigns the official extension ID expected by the WebSocket allowlist, and `scripts/e2e-run` isolates vault/broker environment variables and cleans up scoped OS keychain keys in real-keychain mode.
- The ITSM pack no longer names a nonexistent `chg_model_state_transition` table (`sttrm_state_transition` is used instead), and the skill description distinguishes ServiceNow record numbers (`INC0010001`) from Jira keys (`INC-123`).

## [0.11.0] - 2026-11-20

### Security

- The `snu` bridge refuses WebSocket connections from web pages. It accepted any origin, so a page open in the browser could connect to `ws://127.0.0.1:1978`, replace the SN-Utils helper tab, and receive agent requests including session tokens. Only extension pages (`chrome-extension://`, `moz-extension://`, `safari-web-extension://`) and native clients without an `Origin` are accepted, and only extension pages receive the bridge's `bridgeId`. As with SN-Utils' own bridge, local programs cannot be authenticated and can still connect.
- SN-Utils security gates set to "approve" now hold the action until it is approved in the helper tab's Review Queue. snow-cli ran such actions (REST deletes, batch deletes, UI actions) without approval; only background scripts, which SN-Utils reviews itself, were held. snow-cli now uses SN-Utils' review protocol (`reviewRequest`, `executeApproved`); a rejection returns `SNU_REVIEW_REJECTED` with the reviewer's note, and a helper that cannot hold commands fails with `SNU_REVIEW_UNSUPPORTED` instead of running the action. The gate is checked again after approval, so turning it off while a card is open stops the action; a reply lost after approval is reported as `SNU_APPROVED_NO_REPLY` (it may have run), and a retry that would need a new approval is not sent. **Breaking:** `snu page run-ui-action` needs `--url` for one exact instance; `--tab-id` and wildcard patterns are refused, because SN-Utils cannot tell which instance they select.
- `snu` commands enforce the SN-Utils Agent Access settings the way SN-Utils' own bridge (`@snutils/snu` 0.6.6) does. snow-cli ignored the `updateRecords` gate (SN-Utils 10.2+), so `snu page run-ui-action` could commit a form the user had set to off or approve; it now requires `updateRecords` (falling back to `createArtifacts` on older helpers), or `deleteRecords` when the action name mentions delete or destroy. A Batch API call (`POST /api/now/v1/batch`) is classified by its sub-requests, so a batched DELETE needs `deleteRecords`. A command that targets tabs by pattern must be allowed on every authorized instance the pattern matches.

### Added

- Windows users can install with Scoop: `scoop bucket add ewatch https://github.com/ewatch/scoop-bucket`, then `scoop install ewatch/snow-cli`. Releases notify the bucket, which updates its manifest from the release's `SHA256SUMS`.
- `domain table <table> --counts` counts records per domain from one Aggregate API request, with names and display paths, scoped to the session's visible domains. For admin or `query_no_domain_table_api` sessions it also reports `hidden` records from two Table API totals. The Aggregate API ignores `sysparm_query_no_domain` even with the role.
- `domain table --counts all` counts across all domains with one read-only `GlideAggregate` background script. It is admin-only and denied in `snow-cli-ro`. `--counts` without a value (or `--counts visible`) keeps the Aggregate API counts for visible domains.
- `table list` and `table get --with-domain` add `sys_domain`, `sys_domain_path`, and a resolved `sys_domain_name` to records; lists add a `domains_in_page` summary.
- `domain status` reports `separation_in_use: true` when the user's home domain is not `global`, which works without access to `sys_properties`.
- `table find <text>` finds tables whose name or label contains the text, from `sys_db_object`. Rows have `name`, `label`, `extends` (the parent table), and `scope`, use the `table list` envelope, and are bounded to 20 by default. Available in `snow-cli-ro`.
- `table choices <table> [field]` lists active choice values and labels from `sys_choice`. It walks the table hierarchy, so `incident.priority` returns the choices defined on `task`, and each row names the table that defines it. `--language` defaults to `en`. Available in `snow-cli-ro`.
- Usage errors now say what to do next. An unknown subcommand lists the valid ones and suggests the likely call (`snow-cli table incident` suggests `table list incident`; `snow-cli codesearch foo` suggests `codesearch search 'foo'`). An unknown option lists the command's options instead of clap's misleading "use '-- --x'" tip. `snow-cli-ro` explains when a command is missing because it writes. Exit code stays 2.

### Changed

- Dependencies are updated to their latest compatible versions, including the 2026-11 RustSec fixes for `quinn-proto` and `quinn-udp`.
- TOON output follows TOON spec v4.4 (toon-format 0.7). Empty arrays now encode as `key: []` instead of `key[0]:`. Other shapes are unchanged.
- `domain table` reports `has_sys_domain: false` when the dictionary is readable and the table has no `sys_domain` field; `null` now only means the dictionary could not be read.
- `--query-no-domain` prints a warning when the session has neither `admin` nor `query_no_domain_table_api`, because ServiceNow silently ignores the option in that case.
- **Breaking:** `attachment list` returns the `table list` envelope (`total`, `returned`, `offset`, `next_offset`, `truncated`, `records`) instead of a bare array, and is bounded to 20 attachments by default. Use `--limit`, `--offset`, or `--all`.
- `profile add`, `edit`, `default`, and `remove` honor `--output` instead of always printing JSON. `profile current` and `profile show` print compact JSON for `--output json`.
- `api` and `script run` on custom endpoints print compact JSON for `--output json`, like every other command. Previously they pretty-printed it.

### Fixed

- Commands that print one object (for example `profile default`, `profile remove`) work with `--output csv`: a header row and one value row. Previously the change was saved and then printing failed.
- Command-line arguments that are not valid UTF-8 (for example a file path on Linux) reach the command unchanged again.
- `snu` works with SN-Utils 10.3. The bridge sends a private `bridgeId` (kept in `snu-bridge-id` beside the config file), so after one manual `/token` SN-Utils refreshes session tokens automatically, including the automatic `/token` that `snu wait-token` relies on. A replaced helper tab is closed with code 4001 and an automatic reconnect (`?resume=1`) is told to stand by with 4002 while another helper is live, so two helper tabs no longer take the connection from each other every second. `snu screenshot` needs the `browserDebugger` gate only for debugger capture, as in SN-Utils.
- `profile sdk list`, `import`, and `export` and `auth login --also-now-sdk` work with now-sdk 4.14+, which moved aliases from the `ServiceNow` / `now-sdk` keychain entry into an encrypted `~/.now-sdk/credentials.enc`. snow-cli read a stale pre-migration copy and exported aliases now-sdk never saw. It now uses the encrypted file whenever it or its key exists, honoring `SN_SDK_CREDENTIALS_DIR`, `SN_SDK_KEY_SOURCE`, and `SN_SDK_ENCRYPTION_KEY`, and keeps writing the keychain entry only when no encrypted store exists. A file whose key is missing or wrong is reported as `NOW_SDK_CREDENTIALS_UNREADABLE` and never modified. Writes are atomic and are never rolled back, so another tool's concurrent change cannot be overwritten by a restore; snow-cli restricts the permissions only of a credentials directory it created. Temporary files use unpredictable names, and with no home directory snow-cli never writes credentials into the current directory.
- `table stats --having` works. The Aggregate API rejected the raw clause with HTTP 400 ("Invalid HAVING clause"); `count>5` is now sent as `count^*^>^5` and `avg(priority)>=2` as `avg^priority^>=^2`. Comma-separated clauses must all match, and native `aggregate^field^operator^value` clauses are sent unchanged.
- `attachment list` no longer sends `sysparm_fields`, which the Attachment API ignores, and keeps only the seven metadata fields client-side instead of about 20 columns.
- `profile list` prints profiles sorted by name instead of in a different order on every run, and saving the config keeps the `[profiles.*]` sections in file order instead of reshuffling them.
- `session switch application` accepts the id `session show` reports for the current application. Live instances report Global as a sys_id while the picker lists it as `global`, so switching to the already-current application failed. An unknown or ambiguous context is now a `VALIDATION_ERROR` (exit 2) instead of `INTERNAL_ERROR`.

## [0.10.0] - 2026-10-15

### Security

- **Breaking:** `--instance` no longer sends a profile's credentials to another instance. An override must match the profile's scheme, host, and port; otherwise the command fails with `INSTANCE_MISMATCH` (config class, exit 2) before any credential is read. Previously the stored password or token was sent to any URL that passed shape validation, so a prompt-injected `--instance` could leak it. To use another instance, add a profile for it and select it with `--profile`.
- **Breaking:** `auth token` prints only OAuth2 access tokens by default. For Basic profiles it printed `base64(username:password)`, which decodes to the password, and for API-key profiles the stored key. Those profiles now fail with `VALIDATION_ERROR` before the keychain is read unless `--reveal` is passed.

### Fixed

- `script run` output no longer shows `<redacted>` inside ordinary words. Redaction removed every cookie value as a substring, so short preference cookies (for example a language cookie `en`) turned "Incident" into `Incid<redacted>t`. Only session and token cookies of at least 8 characters are now redacted; the password, `Authorization` header, and `X-UserToken` are still always redacted.
- JSON, JSONL, and TOON output now lists record fields in a stable, sorted key order. Previously the order changed between identical runs.

### Changed

- **Breaking:** `scope list` output is bounded to 20 rows by default (pass `--all` for the previous behavior), with `--limit`, `--offset`, and `--all`. It adds `offset`, `returned`, `truncated`, and `next_offset` like `table list`; `counts` still cover every matching row. On a PDI the unbounded list was about 2,200 rows (418 KB).
- E2E artifacts keep the instance URL and username visible by default and no longer redact them inside other words (`sys_[REDACTED]istrative`). Credentials are still always redacted. Set `SNOW_E2E_REDACT_IDENTITY=1` to replace them with `<instance>` and `<user>` for published artifacts; the release E2E tester uses it.
- E2E `shell` steps are expanded by bash at run time instead of by the scenario parser, so `$SNOW_E2E_PASSWORD` no longer appears in the `bash -c` command line visible to `ps`.
- E2E runs now use a per-run file keychain by default, deleted with the run's scratch directory. Previously `profile sdk export` and `import` scenarios wrote aliases with the test instance's credentials into the user's real now-sdk alias store and left them there. Set `SNOW_E2E_REAL_KEYCHAIN=1` to test the OS keychain; the now-sdk export and import scenarios are then skipped.

## [0.9.0] - 2026-10-15

### Added

- `auth status --verify` makes an authenticated identity request plus a best-effort build lookup and reports `verified`, the session user (`verified_user`, `verified_user_sys_id`), `latency_ms`, and a best-effort `build`. On failure it reports `verification_error` and exits non-zero. It is available in `snow-cli-ro`.
- Added ServiceNow SDK OAuth manual-code login with `auth login --sdk-oauth` and optional `--code-stdin`, without a localhost callback listener.
- Added instance-bound native cookie sessions with `session login`, `attach`, `show`, `options`, `switch`, and `forget`; credentials remain in the OS keychain. Read-only mode excludes login and context switching.
- Added domain-aware table reads and domain inspection commands, explicit `--query-no-domain`, and verified native domain/application/update-set context switching.
- Added explicit table-list paging metadata (`offset` and `next_offset`) and opt-in `--preview` metadata for oversized table and Code Search fields; `--full` remains a lossless escape hatch.
- Added cross-family response-contract tests for both binaries and supported output formats.
- Added `seed apply` and `seed cleanup`. Seed specs are validated offline and planned in dependency order; `seed apply` supports `--dry-run`, template expansion, round-robin references, and per-record run tracking, and `seed cleanup` deletes tracked records in reverse order after an instance check, with `--dry-run` and confirmation. Seeding uses the Table API.
- Added `data export --import-ready` to prepare a create-only JSON dataset from readable source dictionary metadata. It omits system-managed, read-only, unreadable, and unsupported field types and reports them in `preparation.omitted_fields`; references are not remapped, so validate on the destination.
- Import validation failures now include bounded, value-free itemized `error.issues` (`kind`, optional `field` and `record_index`, `message`) with `issue_count` and `issues_truncated`.

### Changed

- **Breaking:** `script run` against `/sys.scripts.do` now returns structured execution results for JSON, JSONL, TOON, and auto output (`output`, `duration_ms`, `scope`, `history_sys_id`, `errors`); text/CSV and custom endpoints retain their existing passthrough behavior.
- **Breaking:** `import-set load` now exits nonzero for row-level errors by default while preserving its detailed result on stdout. Use `--allow-row-errors` to explicitly accept partial failures; `--fail-on-error` remains a compatibility flag. `data import --import-set-table` retains its opt-in `--fail-on-error` behavior.
- **Breaking:** Known local validation, configuration, credential, transport, and I/O failures now use specific error codes and exit classifications instead of generic internal errors. Runtime JSON errors add mandatory `class` and conservative `retry` guidance; no automatic mutation retry is introduced. Clap usage diagnostics remain human-readable.
- **Breaking:** Table and Code Search field content is lossless by default. Previously values over 2000 characters were cut with inline `[truncated N of M chars]` markers and `fields_truncated` metadata. Shortening now requires `--preview`, with separate machine-readable metadata rather than inline markers; preview is rejected with CSV output.
- Refactored SN-Utils WebSocket action dispatch and updated Rust and Astro dependencies.
- Refreshed Astro documentation, base-path link processing, Homebrew upgrade instructions, piped installer environment examples, and read-only quick-start guidance.
- **Breaking:** `auth login` verifies stored passwords, API tokens, and OAuth client secrets (client-credentials and password grant) with one identity request. It reports `"status":"verified"` with `verified_user` and `verified_user_sys_id`; when the instance rejects the credentials it reports `"status":"stored"`, `verified: false`, and `verification_error`, keeps the secret, and exits non-zero. It previously printed `"status":"authenticated"` without contacting the instance, even for a wrong password. `--no-verify` stores without a request and reports `"status":"stored"`. Authorization-code logins now report `"status":"verified"`. All `auth` output except `auth token` now honours `--output`.
- **Breaking:** `auth status` no longer reports `authenticated`. That field only meant a credential was stored, yet read as "the instance accepted it". It is replaced by `credentials_present`; use `auth status --verify` and its `verified` field for a real server check. The output now honours `--output` and is compact JSON by default.
- `table schema` now returns the effective schema by default: columns inherited from parent tables are included (found by walking `sys_db_object.super_class`), each column is tagged with its defining `table`, and a child override replaces the parent definition. Use `--own-only` for columns defined on the table itself. `--include-inherited` is still accepted but hidden, since it is now the default; it previously returned only the table's own columns because `nameINSTANCEOF` does not work on `sys_dictionary.name`. `data validate` also uses the deduplicated effective schema.

### Fixed

- `script run` now rejects recognized ServiceNow execution diagnostics with `SCRIPT_EXECUTION_FAILED`, nonzero exit, and no success output; scripts may already have had side effects.
- `import-set load --output csv` is rejected before any mutation.
- Code Search now resolves scoped searches correctly and bounds grouped hits.
- Native cookie sessions now honor server expiry attributes. Context switching rejects missing or malformed picker selections before mutation and during read-back, rather than claiming verified success with unknown context.
- Native bootstrap HTTP failures and context-switch failures preserve their status and typed runtime classifications. Uncertain context switches, including incomplete context after the request, report `SESSION_SWITCH_UNCERTAIN` with `manual_review` guidance. Malformed successful OAuth token responses are classified as remote transport response errors, not local JSON validation errors.
- Invalid session input and zero domain limits report validation errors before network requests. Added all ten domain/session E2E scenario files with explicit native-UI and domain-separation capability gates, backed by a mock execution of the complete scenario matrix.
- Piped tracing output no longer includes ANSI colors.
- OAuth authorization-code callbacks now read the complete request headers, so a callback split across several TCP reads no longer fails.
- API errors now report the ServiceNow cause. The standard `{"error":{"message","detail"}}` envelope is surfaced in the structured JSON error after secret scrubbing and length bounding, with specific codes `INVALID_TABLE`, `RECORD_NOT_FOUND`, and `ACL_DENIED` where the message is unambiguous. The default-level `API request failed` log line that printed the raw response body on stderr is now a body-free `debug` event.
- `table list --order-by` and `data export --order-by` now sort. They previously sent `sysparm_orderby`, which the Table API ignores, so results came back in default order. Sort keys are now appended to `sysparm_query` as `ORDERBY`/`ORDERBYDESC` clauses; `-field` and `field:desc` sort descending, several keys can be comma-separated, and invalid specs are rejected before any request. Dataset package `order_by` entries use the same syntax.

### Security

- Updated rustls to 0.23.46 to address RUSTSEC-2026-0285, RUSTSEC-2026-0346, RUSTSEC-2026-0347, RUSTSEC-2026-0348, and RUSTSEC-2026-0349, and the docs-site http-cache-semantics dependency to 4.3.0 (GHSA-ch52-4w7c-c8xp).
- Hardened HTTP, SN-Utils, script, configuration, and runtime failure diagnostics: secret-like values are scrubbed, messages are bounded, and sensitive bodies, URLs, source excerpts, and stack traces are withheld from normal error output.

## [0.8.0] - 2026-08-25

### Added

- Added SN-Utils helper capability negotiation with redacted build, license-tier, and per-instance security-gate status in `snu check-connection`.
- Added community Agent API commands for context reads, browser-session REST requests, parent/reference options, live form state, field updates, UI actions, element clicks, and navigation. Pro-only code search and CDP debugger actions remain intentionally excluded.
- Added read-only mirrors for safe SN-Utils context, REST GET, form-state, and records-metadata operations while keeping page and instance mutations unavailable in `snow-cli-ro`.

### Changed

- Background-script commands now use the correlated `agentRunBackgroundScript` API with an atomic `executeBackgroundScript` fallback for legacy helpers.
- The SN-Utils E2E harness now supports current and legacy authorization interfaces, extension metadata capture, disposable gate configuration, and deterministic page-tab targeting.
- Screenshots now resolve the selected instance session before dispatch so the `browserDebugger` gate can be preflighted for URL-pattern and tab-id targets.

### Security

- Gated actions are classified and preflighted before reaching the browser socket. Blocked, unauthorized, unavailable, paused, and approval-timeout states return structured, secret-free errors while the browser extension remains the final enforcement and approval authority.
- Gate decisions are bound atomically to the helper WebSocket generation and negotiated support state; stale revisions, reconnect races, omitted instance authorization, and contradictory capability downgrades fail closed.
- Hardened Agent REST endpoint validation, response token redaction, session-probe handling, and serialized legacy mutation dispatch.

### Validation

- Passed the complete local test, Clippy, formatting, documentation-build, and 78-command E2E coverage gates.
- Passed the reviewed live SN-Utils matrix: 32 passed, 0 failed, 0 skipped with current helper authorization and all disposable security gates enabled in automatic mode.

## [0.7.0] - 2026-07-21

### Added

- `scope inspect` and `scope inventory` (and their read-only mirrors) now accept `--limit N` to bound artifact enumeration, threading a per-table cap through enumeration and counting via the `X-Total-Count` header instead of paginating every matching row. Enumerating the platform `global` scope unbounded is refused (pass `--limit`), and capped tables emit truncation warnings.
- The `snu` broker and bridge listen addresses can be overridden via the `SNOW_CLI_SNU_WS_ADDR` and `SNOW_CLI_SNU_BROKER_ADDR` environment variables (defaults `127.0.0.1:1978` / `127.0.0.1:1979`), so an automated second SN-Utils connection no longer evicts an already-connected ScriptSync browser tab.

### Fixed

- `script run` against the background-script form endpoint now resolves a human-readable `--scope` name to its `sys_scope` sys_id before submitting, instead of sending the name verbatim; the `global` scope and raw sys_ids are passed through unchanged.
- `snu create-record` now fails when SN-Utils returns an error or a response without a 32-hex `sys_id`, instead of reporting a false success; it also reads the `newRecord` response key.

### Changed

- Updated dependencies: `indicatif` 0.18.5 → 0.18.6, `clap_complete` 4.6.5 → 4.6.7, `rand` 0.10.1 → 0.10.2, `open` 5.3.6 → 5.4.0, and `uuid` 1.23.4 → 1.23.5.

## [0.6.0] - 2026-07-17

### Added

- Bounded `table list` defaults for agent workflows: at most 20 records without `--limit`, a new `--all` flag for full fetches, and a compact table-aware field projection without `--fields` (pass `'*'` for every field). List responses carry `total`/`returned`/`truncated` result metadata in every format except CSV.
- Per-field content cap for `table list` and `table get`: field values longer than 2,000 characters are cut with an inline `… [truncated N of M chars; use --full]` size hint, list metadata reports `fields_truncated`, and the new `--full` flag disables the cap.
- Added `table stats` backed by the Aggregate API (`GET /api/now/stats/{table}`): returns record counts by default and supports `--group-by`, `--avg`, `--min`, `--max`, `--sum`, and `--having` for grouped aggregates. Available in `snow-cli-ro` as a read-only command.
- Added an opt-in `graphql query` command for the ServiceNow GraphQL API.
- Added a token-efficient `auto` output format and made the chosen default output format persistent.
- Added a `skill install` command for installing agent skills.
- Added a declarative e2e scenario harness (`scripts/e2e-run`, `tests/e2e/scenarios/**/*.toml`) with a coverage gate, validated against a real PDI.
- Added a CI workflow running `cargo fmt --check`, `cargo clippy -D warnings`, and `cargo test` on every PR and push to main.

### Changed

- Condensed the `snu` after-help from ~4.3 KB to ~1.3 KB for token economy; the operational detail it carried (broker env vars, `check-connection --verify` semantics, mutation channel) moved to the book's `snu` page, which the help now links.
- Reworked the `snu` integration around a broker-owned WebSocket connection manager with probe-before-prompt reauthentication and resilient mutation parsing; update/delete mutations now go through the background-script bridge instead of cookie-less REST.

### Fixed

- Fixed `snu check-connection` and `snu get-instance-info` hanging against the legacy bridge protocol.
- Mapped empty background-script output to an expired-session hint instead of a confusing parse error.
- Fixed e2e scenario temp-file templates that BSD `mktemp` never randomized, which caused silent setup-step failures and stale-file collisions between runs; scenario setup steps now fail fast.

### Security

- Wrapped OAuth tokens and `now-sdk` credentials in a `Secret<T>` type so they are redacted from `Debug` output and logs.
- Identifiers are now strictly validated: path-traversal sequences are rejected and `sys_id` values must be 32-hex, backed by `TableName`/`SysId` newtypes used throughout the request path.

## [0.5.1] - 2026-06-24

### Added

- Added `snu create-record` and `snu app-meta` commands.
- Routed `g_ck` per instance and added session cache controls.

### Changed

- Migrated the `snu` integration to a persistent broker that stays alive across commands, hardening auth reliability and eliminating repeated `/token` round-trips.

### Fixed

- Fixed the release pipeline so assets are uploaded to a draft GitHub release and the release is published as a final step, which is required now that immutable releases are enabled. Dropped the duplicate `release: published` trigger that raced the tag-push run, and made the workflow build from the dispatched commit so `workflow_dispatch` runs no longer fail when the tag does not yet exist.
- Fixed `snu create-record` to send the request body under the `payload` key.
- Capped the helper-tab connection wait so a missing bridge fails fast.

### Security

- Bumped `quinn-proto` to 0.11.15 to address RUSTSEC-2026-0185, plus routine dependency updates (`rand`, `toml`, `sha2`, `toon-format`).

## [0.4.2] - 2026-06-16

### Fixed

- Fixed the release pipeline, which had never produced working artifacts. Replaced the misconfigured cargo-dist packaging with direct `tar.xz`/`zip` archiving, so macOS, Linux, and Windows archives are built and named `snow-cli-<version>-<target>.<ext>` as the install scripts and Homebrew tap expect.
- Fixed Linux release builds by compiling the `x86_64` and `aarch64` targets through `cross` with `libdbus-1-dev` provided for the target architecture (see `Cross.toml`), resolving the missing `libdbus`/cross-compiler errors.
- Added a release guard that fails fast with a clear message when the git tag does not match the version in `Cargo.toml`.

## [0.4.0] - 2026-05-17

### Added

- Added read-only policy engine and `snow-cli-ro` executable. Commands that mutate ServiceNow data are blocked when the policy is active.
- Added cross-platform install script (`scripts/install.sh`) for easy binary installation on macOS and Linux.
- Added PDI testing guide (`docs/book/pdi-testing.md`) with step-by-step OAuth setup instructions for Personal Developer Instances.
- Added ServiceNow-side OAuth application setup instructions to the OAuth authorization-code + PKCE guide.

### Changed

- Removed `mtls` and `saml` from documented supported auth methods; `browser-session` (cookie-based) is the current SSO workaround.
- Updated `docs/PLAN.md` to reflect that `attachment` and `data` commands are fully implemented.
- Updated installation docs to cover the install script, pre-built binaries, and build-from-source paths.

### Validation

- `cargo fmt`
- `cargo clippy -- -D warnings`
- `cargo test`

## [0.3.1] - 2026-05-11

### Security

- Restricted authenticated requests to the configured ServiceNow origin and reject off-origin absolute URLs before credentials are sent.
- Changed the ServiceNow form-login fallback from GET query parameters to POST form bodies so passwords no longer appear in URLs.
- Redacted sensitive HTTP debug data and API error bodies by default; sensitive output now requires explicit opt-in.
- Updated `snow-cli auth token` for OAuth2 profiles to print a short-lived access token instead of stored client secrets.
- Added stricter validation for instance URLs, table names, path segments, encoded-query literals, attachment filenames, and dataset package file names.
- Limited OAuth authorization-code redirect listeners to loopback hosts and hardened callback state/PKCE handling.
- Added size limits for stdin request bodies and attachment uploads to reduce oversized-input risk.
- Neutralized formula-like CSV cell values to protect spreadsheet users from CSV injection.
- Gated the plaintext test keychain store behind explicit unsafe opt-in and tightened Unix file permissions.
- Added weekly dependency/security monitoring with Dependabot and `cargo audit`; release workflow permissions now follow least-privilege defaults.

### Added

- Added stdin-based secret input flags for auth flows, including `--password-stdin`, `--token-stdin`, `--client-secret-stdin`, and `--session-cookie-stdin`.
- Added changelog-driven GitHub release notes.
- Expanded the mdBook command reference and added an OAuth authorization-code + PKCE guide.
- Polished help output and long-running interactive waits with a stderr-only snowflake spinner.

### Changed

- GitHub releases now publish only platform archives plus a consolidated `SHA256SUMS` file; installer scripts are intentionally not uploaded.
- Some previously tolerated but unsafe inputs are now rejected earlier with clearer validation errors.

### Validation

- `cargo fmt`
- `cargo clippy -- -D warnings`
- `cargo test`

## [0.3.0] - 2026-05-05

### Added

- Added JSON Lines output via `--output jsonl` / `--format jsonl`.
  - Array outputs are emitted as one compact JSON value per line.
  - Object and scalar outputs are emitted as a single compact JSON line.
- Added TOON output via `--output toon` / `--format toon` for LLM-friendly, token-efficient structured output.
  - Uses the official `toon-format` Rust crate.
  - Supports general JSON-shaped output, including nested and irregular API responses.
  - Best suited for arrays of similarly shaped ServiceNow records.
- Added `--format` as an alias for the existing global `--output` flag.

### Changed

- Bumped crate version from `0.2.0` to `0.3.0`.
- Extended output handling across table, schema, profile/config, raw API, script, scope, and data workflows so the new formats are available consistently where structured output is produced.

### Validation

- `cargo test`
- `cargo clippy -- -D warnings`
