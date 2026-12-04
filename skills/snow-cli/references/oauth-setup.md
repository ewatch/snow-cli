# OAuth 2.0 Setup, Instance Discovery & Credential Storage

Use when connecting to an unconfigured ServiceNow instance, checking saved `now-sdk` aliases, setting up OAuth login for `snow-cli` / `snow-cli-ro`, fixing a failed login, or helping a user whose config lives outside `~/.servicenow` (`SNOW_CLI_CONFIG`).

**Agent safety rule:** Do **not** run `profile add/edit/default`, `profile sdk import`, `profile storage set/migrate`, or `auth login` unless the user explicitly asks. Never ask the user to paste an authorization code, password, or client secret into chat — give them the exact command for their own terminal. Do **not** probe the instance login page with a browser or run `snu check-connection` unless asked for SN-Utils.

## 0. Check existing profiles & `now-sdk` aliases first

Follow [Choose the instance and account](../SKILL.md#11-choose-the-instance-and-account) before creating a profile. A verified matching profile completes discovery.

If the user approves importing a matching Basic alias, run `snow-cli-ro profile sdk import --alias <alias>` and verify with `snow-cli-ro auth status --profile <name> --verify`. OAuth aliases appear as `supported: false`; offer Option A for those or when no matching alias exists.

## 1. Choose the OAuth flow: recommend `--sdk-oauth`

**Whenever a user wants OAuth, recommend Option A.** It needs no ServiceNow admin work, no secret, and no free local port. Offer Option B only when the instance has no active **ServiceNow SDK** app (the login fails with `invalid_client`), or the user's policy requires an own app, scopes, or a client secret.

| Flow | ServiceNow setup | Browser UX |
|---|---|---|
| **A: ServiceNow SDK app (`--sdk-oauth`)** — default | **None**: reuses the built-in **ServiceNow SDK** app (public PKCE client, redirect `/sdk-oauth.do`) | Sign in, click **Allow**, paste the code shown on `/sdk-oauth.do` into the hidden terminal prompt. Works over SSH and in containers. |
| **B: Custom OAuth app + localhost callback** | Admin creates an **Application Registry** record | Browser redirects to a temporary local listener; no paste |

Both use Authorization Code + PKCE (S256), support SSO/MFA, and refresh access tokens automatically.

## 2. Option A: ServiceNow SDK OAuth (`--sdk-oauth`)

Create the profile. Omit `--oauth-scope` so `snow-cli` sends the empty scope the SDK app expects:

```bash
snow-cli-ro profile add sdk \
  --instance https://<instance>.service-now.com \
  --auth-method oauth2 \
  --client-id 543e5655f77746a28228c6009a599dfb \
  --oauth-grant-type authorization-code
```

Have the user run in their own terminal:

```bash
snow-cli-ro auth login --profile sdk --sdk-oauth               # opens the browser
snow-cli-ro auth login --profile sdk --sdk-oauth --no-browser  # prints the URL only
```

1. Open the URL, sign in, click **Allow**.
2. Copy the code shown on `/sdk-oauth.do` and paste it at the hidden `Authorization code:` prompt right away; codes are single-use and expire within minutes. For piped input use `--code-stdin`.
3. `snow-cli` exchanges the code, stores the tokens, and makes one identity request. Success prints `"status":"verified"` with `verified_user`; check that it is the intended account and pass `--profile sdk` on commands. Set it as default only if the user asks.

## 3. Option A troubleshooting (`--sdk-oauth`)

Failed logins print a stderr JSON error whose `detail` names the next step; relay it. By step:

| Where it fails | Meaning | Next step |
|---|---|---|
| Browser shows an error or "access denied" instead of a code | The account may not use the SDK app, or lacks a role the instance requires (likely `sdk_support_admin`) | Admin checks the user's roles and that **ServiceNow SDK** is active |
| `OAuth2 token request failed: invalid_grant` | Code expired, already used, or pasted with extra text | Run the login again and paste only the new code at once |
| `invalid_client` / `unauthorized_client` | Wrong `client_id`, or no active **ServiceNow SDK** app | Check the client ID below; else use Option B |
| `UNAUTHORIZED` on the token request (`server_error`, `access_denied`) | ServiceNow refused a token for this user: missing role (likely `sdk_support_admin`), locked or inactive account | Admin grants the role or compares the user's roles with a colleague who can sign in |
| Login prints `"verified":false`, exit 5, status 401/403 | Signed in, but the user may not use the REST API: a role is missing (likely `sdk_support_admin`) | Token is kept. After the admin fix, `snow-cli-ro auth status --profile sdk --verify` |

Check `sdk_support_admin` first: users whose `--sdk-oauth` login failed lacked it (ServiceNow's SDK docs list `admin` for this login, so treat it as likely, not certain). Someone with access checks it with `snow-cli-ro table list sys_user_has_role --query 'user.user_name=<user>^role.name=sdk_support_admin' --fields role.name,inherited --profile <their-profile>`, or compares all roles by dropping the `^role.name=…` part and adding `--all`, for both users (see [auth-and-identity](auth-and-identity.md)). To check the SDK app's client ID with a working profile:

```bash
snow-cli-ro table list oauth_entity --profile <existing-profile> \
  --query 'name=ServiceNow SDK^active=true' \
  --fields name,client_id,redirect_url,public_client,active --limit 5
```

`--sdk-oauth` itself needs `auth_method = "oauth2"` and `oauth_grant_type = "authorization_code"` (`profile edit sdk --auth-method oauth2 --oauth-grant-type authorization-code`). Outside a terminal, pass `--code-stdin`.

## 4. Option B: Custom OAuth app with localhost callback

1. Admin: **System OAuth > Application Registry** → **New** → **Create an OAuth API endpoint for external clients**. Name `snow-cli`; Redirect URL `http://127.0.0.1:8080/oauth/callback` (must match the profile exactly); Inbound Grant Type **Authorization Code** where shown; **Public Client** checked unless policy needs a secret; **Active**. Copy the **Client ID**.
2. Profile (default callback above, scope `useraccount`):

```bash
snow-cli-ro profile add dev-oauth \
  --instance https://<instance>.service-now.com \
  --auth-method oauth2 --client-id <client_id> \
  --oauth-grant-type authorization-code --oauth-scope useraccount
```

   Another loopback URL (hosts `127.0.0.1`, `localhost`, `::1`): `profile edit dev-oauth --oauth-redirect-host localhost --oauth-redirect-port 8484 --oauth-redirect-path /callback` expects `http://localhost:8484/callback`.
3. User runs `snow-cli-ro auth login --profile dev-oauth` (add `--no-browser` to print the URL). A confidential client pipes its secret: `printf '%s' "$SNOW_CLI_CLIENT_SECRET" | snow-cli-ro auth login --profile dev-oauth --client-secret-stdin`. Login waits up to 5 minutes for the redirect, then verifies like Option A.

Redirect mismatch: the app's Redirect URL, the profile's redirect settings, and the `redirect_uri` printed by `auth login` must match exactly. Port in use: change the port on both sides. A later login without a secret clears a stale stored `client_secret`. `snow-cli auth token` (full binary only) prints the access token.

## 5. Credential storage & custom `SNOW_CLI_CONFIG`

Secrets live in `credentials.enc` next to the active `config.toml`. `snow-cli-ro profile show` reports the config path; `snow-cli-ro profile storage status` reports the storage mode, where it came from, and which key files exist (no keychain prompt).

With `SNOW_CLI_CONFIG`:

- Each directory has its own profiles, vault, and key. Use an absolute path and set it the same way in every shell, IDE, and agent session; without it, the CLI reads `~/.servicenow` and reports `PROFILE_NOT_FOUND` or `CONFIG_NOT_FOUND`.
- Per-profile OS keychain entries from releases before 0.12.0 belong to `~/.servicenow`; a custom config never reads or deletes them on its own. If a missing-login error there names `profile storage migrate`, the user runs `snow-cli profile storage migrate` with that config (`--delete-legacy` is refused there) before any `profile storage set`.

`CREDENTIALS_UNREADABLE`: the vault exists but the active key does not open it. Never delete `credentials.enc`. Check `profile storage status`: a `SNOW_CLI_CREDENTIAL_STORE` or `SNOW_CLI_ENCRYPTION_KEY` set in only some shells selects a different key, so keep the mode in `config.toml`. On Windows, 0.12.0 and 0.13.0 could not read their own keychain key: upgrade. If the key is truly lost, the user renames the file and runs `auth login` per profile.

## Profile discovery outcomes

| Discovery result | Next step |
|---|---|
| One matching profile | Run `snow-cli-ro auth status --profile <name> --verify`. Check instance, `verified`, and `verified_user` against the request, then pass `--profile <name>` on every command. |
| Several matches | Use the explicitly requested profile if present; otherwise list matching profile names and ask which account to use, then verify as above. |
| Verification fails | Missing credentials or 401: offer login for that profile. 403 or 401 right after an OAuth login: see §3. `CREDENTIALS_UNREADABLE`: see §5. Timeout: check connectivity. Keep the requested target throughout. |
| `PROFILE_NOT_FOUND` or `CONFIG_NOT_FOUND` | Ask whether the user keeps a config in `SNOW_CLI_CONFIG` (§5). Otherwise run `snow-cli-ro profile sdk list`, offer to import a matching Basic alias, or offer Option A (`--sdk-oauth`). |
