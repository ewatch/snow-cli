# OAuth 2.0 Setup & Instance Discovery

Use when connecting to an unconfigured ServiceNow instance, checking saved `now-sdk` aliases, or configuring OAuth 2.0 login for `snow-cli` / `snow-cli-ro` (OOB **ServiceNow SDK** `--sdk-oauth` code paste, or a custom OAuth app with localhost callback).

**Agent safety rule:** Do **not** run `profile add/edit/default`, `profile sdk import`, or `auth login` unless the user explicitly asks. Never ask the user to paste an authorization code, password, or client secret into chat — give them the exact command for their own terminal. Do **not** probe the instance login page with a browser or run `snu check-connection` unless asked for SN-Utils.

## 0. Check existing profiles & `now-sdk` aliases first

Follow [Choose the instance and account](../SKILL.md#11-choose-the-instance-and-account) before creating a profile. A verified matching profile completes discovery.

If the user approves importing a matching Basic alias, run `snow-cli-ro profile sdk import --alias <alias>` and verify with `snow-cli-ro auth status --profile <name> --verify`. OAuth aliases appear as `supported: false`; offer Option A for those or when no matching alias exists.

## 1. Choose the OAuth flow

| Flow | ServiceNow setup | Browser UX | Best for |
|---|---|---|---|
| **Option A: OOB ServiceNow SDK (`--sdk-oauth`)** | **None** — reuses built-in active **ServiceNow SDK** `oauth_entity` (`/sdk-oauth.do`, public PKCE, no secret) | Opens `/oauth_auth.do` (or `--no-browser` for manual open); paste code from `/sdk-oauth.do` into terminal | Fastest setup; no admin needed; works over SSH/containers/remote terminals |
| **Option B: Custom OAuth app + localhost callback** | One **System OAuth > Application Registry** record with Redirect URL `http://127.0.0.1:8080/oauth/callback` | Opens browser, signs in, redirects back to temporary local listener automatically | Zero copy/paste; instances without ServiceNow SDK app; custom scopes/lifespans |

Both flows use **Authorization Code + PKCE (S256)**, support SSO/MFA, store tokens securely, and refresh expired access tokens automatically via `refresh_token`.

## 2. Option A: OOB ServiceNow SDK OAuth (`--sdk-oauth`, manual code paste)

Instances with ServiceNow SDK ship a public OAuth client named **ServiceNow SDK** (redirect `/sdk-oauth.do`). After approval, ServiceNow displays an authorization code to paste into the CLI prompt (standard Auth Code + PKCE, not RFC 8628 device flow).

### Step 1: Confirm the Client ID

Use the standard SDK client ID below. If rejected, ask an admin for the active **ServiceNow SDK** client ID in **System OAuth > Application Registry**, or query it with an existing profile:

```bash
snow-cli-ro table list oauth_entity --profile <existing-profile> \
  --query 'name=ServiceNow SDK^active=true' \
  --fields sys_id,name,client_id,redirect_url,public_client,active --limit 5
```

### Step 2: Create the profile

Omit `--oauth-scope` so `snow-cli` sends the empty scope expected by ServiceNow SDK (redirect flags are ignored in `--sdk-oauth` mode):

```bash
snow-cli-ro profile add sdk \
  --instance https://<instance>.service-now.com \
  --auth-method oauth2 \
  --client-id 543e5655f77746a28228c6009a599dfb \
  --oauth-grant-type authorization-code
```

### Step 3: Log in from your terminal

Have the user run in their terminal:

```bash
# Prints URL and opens default browser:
snow-cli-ro auth login --profile sdk --sdk-oauth

# Print URL only (to open in another browser window/profile):
snow-cli-ro auth login --profile sdk --sdk-oauth --no-browser
```

1. Open the printed URL, sign in to ServiceNow, and click **Allow**.
2. Copy the authorization code displayed on `/sdk-oauth.do` and paste it at the hidden `Authorization code:` prompt (never echoed or accepted as a CLI flag).
3. `snow-cli` exchanges the code with PKCE S256 and stores the access + refresh tokens.

For scripted stdin piping (non-TTY), pass `--code-stdin`:

```bash
snow-cli-ro auth login --profile sdk --sdk-oauth --no-browser --code-stdin
```

### Step 4: Verify the selected profile

```bash
snow-cli-ro auth status --profile sdk --verify
```

Check the instance and verified user, and pass `--profile sdk` on commands. Only set it as default if the user asks:

```bash
snow-cli-ro profile default sdk
```

## 3. Option B: Custom OAuth App with Localhost Callback

Use for automatic loopback callback without copy/paste, custom scopes/lifespans, or instances without **ServiceNow SDK**.

### Step 1: Create the OAuth record in ServiceNow

**Via ServiceNow UI:**
1. Go to **System OAuth > Application Registry** (`oauth_entity`) → **New** → **Create an OAuth API endpoint for external clients**.
2. Set:
   - **Name**: `snow-cli`
   - **Redirect URL**: `http://127.0.0.1:8080/oauth/callback` (must match the CLI profile byte-for-byte)
   - **Inbound Grant Type** (newer releases): **Authorization Code** (`authz_code`)
   - **Public Client**: checked (recommended — PKCE without a client secret; add via Form Layout if hidden). Uncheck only if policy requires a confidential secret.
   - **Active**: checked (optionally adjust token lifespans)
3. Click **Submit**, reopen, and copy **Client ID** (and **Client Secret** only if **Public Client** is unchecked).

**Or via full `snow-cli` (only if asked and an admin profile exists):**

```bash
snow-cli table create oauth_entity \
  --data '{"name":"snow-cli","redirect_url":"http://127.0.0.1:8080/oauth/callback","public_client":true,"inbound_grant_type":"authz_code","active":true}'
```

Copy `client_id` from the JSON response.

### Step 2: Create the profile in `snow-cli`

Default callback (`http://127.0.0.1:8080/oauth/callback`, scope `useraccount`):

```bash
snow-cli-ro profile add dev-oauth \
  --instance https://<instance>.service-now.com \
  --auth-method oauth2 \
  --client-id <client_id> \
  --oauth-grant-type authorization-code \
  --oauth-scope useraccount
```

To use another loopback Redirect URL (allowed hosts: `127.0.0.1`, `localhost`, `::1`), match it on the profile:

```bash
snow-cli-ro profile edit dev-oauth \
  --oauth-redirect-host localhost \
  --oauth-redirect-port 8484 \
  --oauth-redirect-path /callback
```

This expects ServiceNow **Redirect URL** `http://localhost:8484/callback`.

### Step 3: Log in from your terminal

Have the user run in their terminal:

```bash
# Public PKCE client (no client secret needed):
snow-cli-ro auth login --profile dev-oauth

# Print URL without auto-opening the browser:
snow-cli-ro auth login --profile dev-oauth --no-browser
```

For a **confidential client** (**Public Client** unchecked), pipe the secret on stdin (never on the command line or in chat):

```bash
printf '%s' "$SNOW_CLI_CLIENT_SECRET" | \
  snow-cli-ro auth login --profile dev-oauth --client-secret-stdin
```

`snow-cli` binds a temporary loopback listener, opens/prints the PKCE S256 + `state` URL, waits up to 5 minutes for the redirect, exchanges the code at `/oauth_token.do`, and stores the tokens.

### Step 4: Verify the selected profile

```bash
snow-cli-ro auth status --profile dev-oauth --verify
```

Check the instance and verified user, and pass `--profile dev-oauth` on commands. Only set it as default if the user asks:

```bash
snow-cli-ro profile default dev-oauth
```

## 4. Troubleshooting & gotchas

- **Redirect URI mismatch:** ServiceNow **Redirect URL**, profile `--oauth-redirect-host` / `--oauth-redirect-port` / `--oauth-redirect-path`, and the `redirect_uri` printed by `auth login` must match exactly (including `http://` and path).
- **Port in use:** Update port with `snow-cli-ro profile edit dev-oauth --oauth-redirect-port 8484` and update ServiceNow **Redirect URL** to match.
- **`--sdk-oauth` rejected:** Requires `auth_method = "oauth2"` and `oauth_grant_type = "authorization_code"`. Fix with `snow-cli-ro profile edit sdk --auth-method oauth2 --oauth-grant-type authorization-code`.
- **Non-TTY error with `--sdk-oauth`:** Fails outside an interactive terminal unless `--code-stdin` is passed.
- **Confidential → public PKCE switch:** Omitting `--client-secret` / `--client-secret-stdin` on a subsequent login automatically clears any stale stored `client_secret`.
- **Inspecting tokens:** `snow-cli auth token --profile dev-oauth` (full binary only) prints the access token for piping; `snow-cli-ro` omits `auth token`.

## Profile discovery outcomes

| Discovery result | Next step |
|---|---|
| One matching profile | Run `snow-cli-ro auth status --profile <name> --verify`. Check instance, `verified`, and `verified_user` against the request, then pass `--profile <name>` on every command. |
| Several matches | Use the explicitly requested profile if present; otherwise list matching profile names and ask which account to use, then verify as above. |
| Verification fails | Missing credentials or 401: offer login for that profile. Timeout: check connectivity. 403: check identity endpoint access. Keep the requested target throughout. |
| `PROFILE_NOT_FOUND` or `CONFIG_NOT_FOUND` | Run `snow-cli-ro profile sdk list`. Offer to import a matching supported Basic alias and verify it. Otherwise offer Option A (`--sdk-oauth`) above. |
