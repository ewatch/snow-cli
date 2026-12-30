# Command reference

`snow-cli` uses a noun-verb command style:

```bash
snow-cli <noun> <verb> [options]
```

Examples:

```bash
snow-cli profile add dev --instance https://dev.service-now.com --auth-method basic --username admin
snow-cli auth login
snow-cli table list incident --query 'active=true' --limit 20
```

Use the pages in this section for command-specific guidance. The built-in help remains the authoritative source for exact usage:

```bash
snow-cli --help
snow-cli <noun> --help
snow-cli <noun> <verb> --help
```

## Global flags

Every command supports these top-level flags:

- `--profile <name>`: use a specific saved profile
- `--instance <url>`: select a different URL form of the active profile's instance; a different scheme, host, or port is refused with `INSTANCE_MISMATCH` so profile credentials are never sent to another instance (add a profile for it instead)
- `--output <json|csv|jsonl|toon|text|auto>`: choose the stdout format; when omitted, `SNOW_CLI_OUTPUT` and then the configured `profile output` default are consulted before falling back to JSON
- `--timeout-secs <seconds>`: override the HTTP timeout for the current command
- `--read-only`: block commands and HTTP methods that can mutate ServiceNow
- `-v`, `-vv`, `-vvv`: increase log verbosity on stderr

## Choose an output format

Use `--output auto` when you want a token-efficient, lossless representation:

```bash
snow-cli --output auto table list incident --limit 5
```

For each payload, `auto` selects the smallest of compact JSON, JSON Lines, and
TOON. It keeps JSON when formats tie. Use an explicit format when a downstream
consumer requires one.

To make a format the default for later commands, persist it with `profile
output`:

```bash
snow-cli profile output auto
```

The precedence is explicit `--output`, then `SNOW_CLI_OUTPUT`, then the
persisted default, then JSON. See [`profile`](/commands/profile/) for
changing or resetting that default.

## Command pages

| Command | What it is for |
|---|---|
| [`profile`](/commands/profile/) | Create, edit, inspect, and switch connection profiles |
| [`auth`](/commands/auth/) | Log in, log out, inspect auth status, and print tokens |
| [`session`](/commands/session/) | Native cookie sessions, context inspection, and verified picker switching |
| [`domain`](/commands/domain/) | Discover domain settings, hierarchy, and inherited field support |
| [`table`](/commands/table/) | CRUD operations, schema inspection, and aggregate stats for ServiceNow tables |
| [`data`](/commands/data/) | Export, validate, and import data artifacts |
| [`scope`](/commands/scope/) | List scopes, inspect scopes, export inventory, and move files between scopes |
| [`attachment`](/commands/attachment/) | List, download, and upload attachments |
| [`import-set`](/commands/import-set/) | Load records into staging tables |
| [`api`](/commands/api/) | Send raw REST requests to arbitrary endpoints |
| [`graphql`](/commands/graphql/) | Submit a document to the optional Now GraphQL endpoint |
| [`script`](/commands/script/) | Run background scripts |
| [`snu`](/commands/snu/) | Drive the SN-Utils browser helper tab |
| [`codesearch`](/commands/codesearch/) | Search code and metadata on an instance |
| [`include`](/commands/include/) | Read script includes by name: `extends` chain, member outline, `--source-of`, `--grep` |
| [`flow`](/commands/flow/) | Show a Flow Designer flow as a compact step tree |
| [`skill`](/commands/skill/) | Install the bundled or hosted agent skill and optional domain packs |
| [`completions`](/commands/completions/) | Generate shell completion scripts |

## Common patterns

### Use a saved profile

```bash
snow-cli --profile prod table list incident --limit 10
```

### Pipe JSON into commands that accept stdin

```bash
echo '{"short_description":"Created from stdin"}' | snow-cli table create incident
echo '{"user_id":"import-user","email":"import-user@example.com"}' | snow-cli import-set load imp_user
```

### Ask the CLI for help at the exact level you need

```bash
snow-cli auth --help
snow-cli auth login --help
snow-cli scope move-file --help
```

### Handle slow or hibernating instances

```bash
snow-cli --timeout-secs 60 table list incident --limit 5
```

The default timeout is 90 seconds. Increase it when an instance is slow,
hibernating, or under load.

### Pass credentials via environment variable (CI/headless)

Instead of storing credentials in the OS keychain, you can provide them
through environment variables for one-off or CI usage:

```bash
export SNOW_CLI_INSTANCE='https://mycompany.service-now.com'
SNOW_CLI_PASSWORD='<password>' snow-cli table list incident --limit 5
SNOW_CLI_API_TOKEN='<token>' snow-cli table list incident --limit 5
```

The credential store is tried first; env vars are used as fallback.

`SNOW_CLI_INSTANCE` names the instance the credentials belong to. They are sent
only when it matches the profile's instance; otherwise the command fails with
`CREDENTIAL_INSTANCE_REQUIRED` or `CREDENTIAL_INSTANCE_MISMATCH`. For several
profiles in one job, use the per-profile forms, for example
`SNOW_CLI_PROFILE_PROD_INSTANCE` and `SNOW_CLI_PROFILE_PROD_PASSWORD`.
