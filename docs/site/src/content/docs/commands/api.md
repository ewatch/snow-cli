# `api`

Use `api` when you want to call a ServiceNow endpoint directly instead of using a higher-level command.

```bash
snow-cli api <verb> [options]
```

All `api` subcommands also accept the global flags from the [command overview](/commands/).

## Supported verbs

- `api get <path>`
- `api poll <path>`
- `api post <path>`
- `api put <path>`
- `api delete <path>`

`<path>` should be a ServiceNow-relative path such as:

```text
/api/now/table/incident?sysparm_limit=1
/api/sn_cicd/progress/<progress_id>
/api/x_myapp/status
```

## Common options

- `-H, --header 'Key: Value'`: add a custom header; repeat the flag to send multiple headers
- `--data <body>`: request body for `post` and `put` (inline string, `@<file>`, or `-` for stdin)

Examples:

```bash
snow-cli api get /api/now/table/incident?sysparm_limit=1
snow-cli-ro api poll /api/sn_cicd/progress/<progress_id> --preset cicd
snow-cli api post /api/x_myapp/action --data '{"dry_run":true}'
snow-cli api post /api/x_myapp/action --data @payload.json
snow-cli api put /api/x_myapp/config --data '{"enabled":true}'
snow-cli api delete /api/x_myapp/config/abc123
snow-cli api get /api/x_myapp/status -H 'X-Trace-Id: abc123'
```

## `api get <path>`

Send a GET request.

```bash
snow-cli api get <path> [-H 'Key: Value']
```

Use this for read-only endpoints.

## `api poll <path>`

Repeatedly send GET requests until a dotted JSON field matches a terminal value. Available in both `snow-cli` and `snow-cli-ro` (method-override headers are blocked in read-only mode).

```bash
snow-cli-ro api poll <path> --until <field=val1,val2,...> [options]
snow-cli-ro api poll /api/sn_cicd/progress/<progress_id> --preset cicd
```

Options:

- `--until <field=val1,val2,...>`: required unless `--preset` is set; dotted JSON path and comma-separated terminal scalar values (strings, numbers, booleans, or `null`)
- `--fail-on <field=val1,val2,...>`: optional failure condition; when matched, prints the final response to stdout and exits `1` with `POLL_FAILED`
- `--preset cicd`: expands to `--until result.status=2,3,4 --fail-on result.status=3,4 --progress-field result.percent_complete` (explicit flags override preset defaults)
- `--interval-secs <n>`: seconds between polls (default `5`, minimum `1`)
- `--max-wait-secs <n>`: total wait budget in seconds before exiting `1` with `POLL_TIMEOUT` (default `600`, minimum `1`; distinct from per-request `--timeout-secs`)
- `--progress-field <field>`: optional dotted JSON field reported on stderr whenever its value changes (updates the interactive spinner on a TTY, or prints `{"progress":{"attempt", "field", "value"}}` JSON lines when stderr is redirected)
- `-H, --header 'Key: Value'`: custom headers (repeatable)

## `api post <path>`

Send a POST request.

```bash
snow-cli api post <path> [--data '{"key":"value"}']
```

If `--data` is omitted and stdin is piped in, the CLI reads the request body from stdin.

Example:

```bash
echo '{"dry_run":true}' | snow-cli api post /api/x_myapp/action
```

## `api put <path>`

Send a PUT request.

```bash
snow-cli api put <path> [--data '{"key":"value"}']
```

Like `post`, this can also read the body from stdin.

## `api delete <path>`

Send a DELETE request.

```bash
snow-cli api delete <path>
```

Use `-H` if the endpoint needs additional headers.

### Shell quoting for URLs with query parameters

URLs containing `?` or `&` must be quoted in most shells (zsh, bash) to prevent glob expansion:

```bash
# Correct — quoted
snow-cli api get '/api/now/table/incident?sysparm_limit=1'
snow-cli api get "/api/now/table/incident?sysparm_limit=1"

# Wrong — will fail in zsh with "no matches found"
snow-cli api get /api/now/table/incident?sysparm_limit=1
```

## Response handling

`snow-cli` prints the raw response body to stdout.

- If the response is valid JSON and you use JSON-like output, the CLI pretty-prints it.
- If the response is not valid JSON, the body is printed as-is.
- `--output csv` prints the raw body unchanged.

This makes `api` the most flexible command when you need an endpoint that does not yet have a dedicated command.

## Related pages

- [`table` command reference](/commands/table/)
- [`script` command reference](/commands/script/)
