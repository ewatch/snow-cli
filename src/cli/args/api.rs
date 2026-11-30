use clap::{Args, Subcommand};

const API_AFTER_HELP: &str = "Examples:\n  snow-cli api get /api/now/table/incident?sysparm_limit=1\n  snow-cli api poll /api/sn_cicd/progress/<id> --preset cicd\n  snow-cli api poll /api/x_myapp/job/123 --until result.state=complete,failed --fail-on result.state=failed --interval-secs 5\n  snow-cli api post /api/x_myapp/action --data '{\"dry_run\":true}'\n  snow-cli api post /api/x_myapp/action --data @payload.json\n  echo '{\"dry_run\":true}' | snow-cli api post /api/x_myapp/action --data -\n  snow-cli api get /api/x_myapp/status -H 'X-Trace-Id:abc123'";
pub(crate) const READ_ONLY_API_AFTER_HELP: &str = "Examples:\n  snow-cli-ro api get /api/now/table/incident?sysparm_limit=1\n  snow-cli-ro api poll /api/sn_cicd/progress/<id> --preset cicd\n  snow-cli-ro api get /api/x_myapp/status -H 'X-Trace-Id:abc123'";
// --- API (raw) ---

#[derive(Args, Debug)]
#[command(after_help = API_AFTER_HELP)]
pub struct ApiArgs {
    #[command(subcommand)]
    pub command: ApiCommands,
}

#[derive(Args, Debug)]
pub struct ApiGetArgs {
    /// API path (e.g., /api/x_myapp/my_endpoint)
    pub path: String,

    /// Custom headers (key:value)
    #[arg(long, short = 'H')]
    pub header: Vec<String>,
}

/// Built-in polling presets for common ServiceNow async endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ApiPollPreset {
    /// ServiceNow CI/CD progress endpoint (`/api/sn_cicd/progress/<id>`):
    /// `--until result.status=2,3,4 --fail-on result.status=3,4 --progress-field result.percent_complete`
    Cicd,
}

/// Default seconds between `api poll` GET requests.
pub const DEFAULT_API_POLL_INTERVAL_SECS: u64 = 5;

/// Default total wait budget (seconds) for `api poll`.
pub const DEFAULT_API_POLL_MAX_WAIT_SECS: u64 = 600;

#[derive(Args, Debug)]
pub struct ApiPollArgs {
    /// API path to poll with GET (e.g., /api/sn_cicd/progress/<id>)
    pub path: String,

    /// Terminal condition as `<dotted.field>=<val1,val2,...>` (e.g., result.status=2,3,4).
    /// Required unless `--preset` is specified.
    #[arg(long, value_name = "FIELD=VALUES", required_unless_present = "preset")]
    pub until: Option<String>,

    /// Failure condition as `<dotted.field>=<val1,val2,...>` (e.g., result.status=3,4).
    /// Prints the final response to stdout and exits 1 with `POLL_FAILED`.
    #[arg(long, value_name = "FIELD=VALUES")]
    pub fail_on: Option<String>,

    /// Built-in preset supplying defaults for --until, --fail-on, and --progress-field
    #[arg(long, value_enum)]
    pub preset: Option<ApiPollPreset>,

    /// Seconds between poll requests (minimum: 1)
    #[arg(long, default_value_t = DEFAULT_API_POLL_INTERVAL_SECS)]
    pub interval_secs: u64,

    /// Maximum total seconds to wait before failing with `POLL_TIMEOUT` (minimum: 1)
    #[arg(long, default_value_t = DEFAULT_API_POLL_MAX_WAIT_SECS)]
    pub max_wait_secs: u64,

    /// Dotted JSON field to report on stderr whenever its value changes (e.g., result.percent_complete)
    #[arg(long, value_name = "FIELD")]
    pub progress_field: Option<String>,

    /// Custom headers (key:value)
    #[arg(long, short = 'H')]
    pub header: Vec<String>,
}

#[derive(Subcommand, Debug)]
pub enum ApiCommands {
    /// Send a GET request
    Get(ApiGetArgs),

    /// Poll a GET endpoint until a JSON field reaches a terminal value
    Poll(ApiPollArgs),

    /// Send a POST request
    Post {
        /// API path
        path: String,

        /// Request body (inline string, `@<file>`, or `-` for stdin; omitted reads piped stdin)
        #[arg(long)]
        data: Option<String>,

        /// Custom headers (key:value)
        #[arg(long, short = 'H')]
        header: Vec<String>,
    },

    /// Send a PUT request
    Put {
        /// API path
        path: String,

        /// Request body (inline string, `@<file>`, or `-` for stdin; omitted reads piped stdin)
        #[arg(long)]
        data: Option<String>,

        /// Custom headers (key:value)
        #[arg(long, short = 'H')]
        header: Vec<String>,
    },

    /// Send a DELETE request
    Delete {
        /// API path
        path: String,

        /// Custom headers (key:value)
        #[arg(long, short = 'H')]
        header: Vec<String>,
    },
}
