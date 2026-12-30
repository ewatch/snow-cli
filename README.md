# snow-cli

`snow-cli` is a cross-platform command-line interface for working with ServiceNow instances. It is designed for developers, automation scripts, CI jobs, coding agents, and LLM workflows that need machine-readable ServiceNow access.

## Documentation

Read the published documentation at **https://ewatch.github.io/snow-cli/**.

The docs include installation instructions, a quick start, configuration and authentication guidance, and the command overview.

## Quick start

```bash
snow-cli profile add dev \
  --instance https://your-instance.service-now.com \
  --auth-method basic \
  --username your-user

snow-cli auth login
snow-cli table list incident --query 'active=true' --limit 20
```

### Common patterns

```bash
# List records with a subset of fields in CSV format
snow-cli --output csv table list incident --fields number,short_description,priority --limit 10

# Get a single record
snow-cli table get incident <sys_id> --fields number,short_description,state

# Labels instead of codes (priority "4 - Low"); both keeps the raw values too
snow-cli table list incident --fields number,priority,state --order-by -sys_created_on --limit 5 --display-value

# Fetch a script include by name and print its source verbatim
snow-cli table get sys_script_include ChangeRequestStateHandler --fields script --raw

# Script include extends chain: member outlines plus two method bodies, one call
snow-cli include show ChangeRequestStateHandler --chain --source-of canMoveTo,_resetModel

# Flow Designer flow as a compact tree: trigger, parallel branches, every step
snow-cli flow show 'Change - Normal - Authorize'

# Inspect table schema before building a query
snow-cli table schema incident --extended | head -20

# Export records to a portable file
snow-cli data export incident --fields number,short_description --limit 50 --out incidents.json

# Fetch every matching record with every field, uncapped (bypasses the bounded defaults)
snow-cli table list incident --all --fields '*' --full

# Handle slow instances
snow-cli --timeout-secs 60 table list incident --limit 5

# Pipe credentials for CI (see auth docs for all env vars)
SNOW_CLI_INSTANCE='https://mycompany.service-now.com' SNOW_CLI_PASSWORD='<password>' \
  snow-cli table get incident <sys_id>
```

### Bounded list defaults and result metadata

`table list` is tuned for agent workflows. Without `--limit` or `--all` it
returns at most 20 records, and without `--fields` it returns a compact
table-aware field projection (pass `--fields '*'` for every field). Except in
CSV output, list responses carry result metadata so truncation is always
detectable:

```json
{ "total": 4381, "returned": 20, "truncated": true, "records": [ ... ] }
```

`total` comes from the server's `X-Total-Count` header and is omitted when the
server does not report one. For complete data set extraction, use
`snow-cli data export`, which keeps its explicit full-export semantics.

Field content is lossless by default. Pass `--preview` to `table list` or
`table get` to shorten oversized string fields at 2,000 characters in
JSON/JSONL/TOON/text/auto output. Preview metadata reports each affected field,
its original and shown character counts, and the `--full` escape hatch. CSV
remains lossless and does not support preview metadata. Without `--preview`,
field values are returned in full; `--full` is accepted as an explicit
lossless option for commands copied from preview workflows.

ServiceNow silently ignores unknown or unreadable field names in `--query`,
`--fields`, and `--order-by`. `table list` reports them under `warnings` (and
on stderr), so an ignored filter term is visible in the first call:

```json
{ "total": 48, "warnings": [ { "code": "UNKNOWN_FIELD", "field": "assigned_two.name", "in": "query", "message": "..." } ], "records": [ ... ] }
```

Use `--check-fields error` to fail instead, or `off` to skip the check.

## Agent-safe read-only access

For agent harnesses that should not mutate ServiceNow through snow-cli, use the
read-only executable:

```bash
snow-cli-ro --profile readonly table list incident --query 'active=true' --limit 20
snow-cli-ro --profile readonly api get /api/x_myapp/status
```

`snow-cli-ro` exposes a reduced read-only command surface and runs with a locked
read-only policy. The full binary also supports `--read-only` for the same policy
enforcement while retaining the full parser surface. For stronger guarantees,
expose only `snow-cli-ro` to agents and use read-only ServiceNow credentials.
See [`docs/design/read-only-mode.md`](docs/design/read-only-mode.md).

## Development

```bash
cargo fmt -- --check
cargo test
cargo clippy -- -D warnings
```

See the [documentation site](https://ewatch.github.io/snow-cli/) and the Markdown files under [`docs/`](docs/) for more details.

### Domain-separated instances

Run `snow-cli domain status`, `snow-cli domain list`, and
`snow-cli domain table incident` before interpreting domain-sensitive reads.
`table list/stats --domain global|<domain_sys_id>` filters exact record ownership;
`table list/get --query-no-domain` explicitly requests privileged cross-domain
Table API reads. Normal reads retain server visibility and ACLs. These workflows
are also available in `snow-cli-ro`. See
[domain-aware reads](docs/design/domain-separation.md) for the access model and
verification limits.

## Native session context

Native cookie profiles support session inspection and verified domain, application,
and update-set switching without SN-Utils:

```bash
snow-cli --profile dev session login dev-session
snow-cli --profile dev-session session show
snow-cli --profile dev-session session options domain
snow-cli --profile dev-session session switch domain <domain_sys_id>
snow-cli --profile dev-session table list incident --limit 20
```

Cookies and CSRF tokens persist in the encrypted credential vault (`~/.servicenow/credentials.enc`). Native UI endpoints depend on
the instance release; see the [session reference](docs/site/src/content/docs/commands/session.md)
for attachment, expiry, read-only behavior, and context limits.
