use clap::{Args, Subcommand};

use crate::models::identifiers::{SysId, TableName};
use crate::models::order_by::OrderBy;

const SNU_AFTER_HELP: &str = "Examples:\n  snow-cli snu check-connection --verify\n  snow-cli snu query incident --query 'active=true' --fields sys_id,number --limit 10\n  snow-cli snu get-record incident <sys_id> --fields sys_id,number,short_description\n  snow-cli snu update-record sys_script_include <sys_id> --field script --content 'gs.info(\"hello\")'\n  snow-cli snu execute-bg-script --code 'gs.info(\"hello from SN-Utils\")'\n  snow-cli --instance https://dev12345.service-now.com snu query incident --query 'active=true'\n  snow-cli snu broker status\n\nNotes:\n  - Requires the SN-Utils browser extension with its ScriptSync helper tab open. Commands auto-start a local broker on 127.0.0.1:1978; run /token in a ServiceNow tab when prompted. Stop sn-scriptsync first if it owns that port.\n  - When the browser holds sessions for several instances, pass the global --instance <url-or-host> to pick one; `snu broker status` lists live sessions and `snu broker clear` drops cached ones.\n  - `snu update-record` and `snu delete-record` run as server-side background scripts over the bridge; `snu delete-record --dry-run` only previews matches and never deletes.\n  - Full command list, token/session lifecycle, and troubleshooting: https://ewatch.github.io/snow-cli/commands/snu.html";
pub(crate) const READ_ONLY_SNU_AFTER_HELP: &str = "Examples:\n  snow-cli-ro snu check-connection --verify\n  snow-cli-ro snu query incident --query 'active=true' --fields sys_id,number --limit 10\n  snow-cli-ro snu get-record incident <sys_id> --fields sys_id,number,short_description\n  snow-cli-ro --instance https://dev12345.service-now.com snu query incident --query 'active=true'\n  snow-cli-ro snu broker status\n\nNotes:\n  - Requires the SN-Utils browser extension with its ScriptSync helper tab open. Commands auto-start a local broker on 127.0.0.1:1978; run /token in a ServiceNow tab when prompted. Stop sn-scriptsync first if it owns that port.\n  - Full command list, token/session lifecycle, and troubleshooting: https://ewatch.github.io/snow-cli/commands/snu.html";
pub const DEFAULT_SNU_TIMEOUT_SECS: u64 = 180;
/// Fast-fail default timeout for `snu check-connection` diagnostics so probing
/// bridge health without an open helper tab does not block for minutes.
pub const DEFAULT_SNU_CHECK_CONNECTION_TIMEOUT_SECS: u64 = 5;
/// Default sysparm_fields used by snu record reads (query, get-record).
pub const DEFAULT_SNU_FIELDS: &str = "sys_id,number,short_description";
// --- SN-Utils bridge ---

#[derive(Args, Debug)]
#[command(after_help = SNU_AFTER_HELP)]
pub struct SnuArgs {
    #[command(subcommand)]
    pub command: SnuCommands,
}

#[derive(Args, Debug)]
pub struct SnuCheckConnectionArgs {
    /// Seconds to wait for helper/session/response
    #[arg(long, default_value_t = DEFAULT_SNU_CHECK_CONNECTION_TIMEOUT_SECS)]
    pub timeout_secs: u64,
    /// Also probe ServiceNow with the cached session to prove the g_ck
    /// token is still valid (adds `token_valid` to the output and exits
    /// non-zero when disconnected or verification fails)
    #[arg(long)]
    pub verify: bool,
}

#[derive(Args, Debug)]
pub struct SnuTimeoutArgs {
    /// Seconds to wait for helper/session/response
    #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
    pub timeout_secs: u64,
}

#[derive(Args, Debug)]
pub struct SnuQueryArgs {
    /// Table name
    pub table: TableName,

    /// Encoded query
    #[arg(long)]
    pub query: Option<String>,

    /// Comma-separated sysparm_fields
    #[arg(long, default_value = DEFAULT_SNU_FIELDS)]
    pub fields: String,

    /// Maximum records to return
    #[arg(long, default_value = "10")]
    pub limit: u32,

    /// Sort order: field (ascending), -field or field:desc (descending), or ORDERBY clauses
    #[arg(long, allow_hyphen_values = true)]
    pub order_by: Option<OrderBy>,

    /// Seconds to wait for helper/session/response
    #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
    pub timeout_secs: u64,
}

#[derive(Args, Debug)]
pub struct SnuAppMetaArgs {
    /// Application scope or sys_id (sysparm_transaction_scope)
    pub app_id: String,

    /// Seconds to wait for helper/session/response
    #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
    pub timeout_secs: u64,
}

#[derive(Args, Debug)]
pub struct SnuGetRecordArgs {
    /// Table name
    pub table: TableName,

    /// Record sys_id
    pub sys_id: SysId,

    /// Optional comma-separated fields list
    #[arg(long)]
    pub fields: Option<String>,

    /// Seconds to wait for helper/session/response
    #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
    pub timeout_secs: u64,
}

#[derive(Args, Debug)]
pub struct SnuSchemaArgs {
    /// Table name
    pub table: TableName,

    /// Seconds to wait for helper/session/response
    #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
    pub timeout_secs: u64,
}

#[derive(Args, Debug)]
pub struct SnuScreenshotArgs {
    /// Browser tab URL/pattern to capture
    #[arg(long)]
    pub url: Option<String>,

    /// Specific browser tab id to capture
    #[arg(long)]
    pub tab_id: Option<u64>,

    /// Output PNG path; defaults to the helper-provided filename
    #[arg(long = "out", short = 'o')]
    pub out_path: Option<String>,

    /// Seconds to wait for helper/session/response
    #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
    pub timeout_secs: u64,
}

#[derive(Args, Debug)]
pub struct SnuPageFormStateArgs {
    /// Comma-separated field names; omit to read all form fields
    #[arg(long, value_delimiter = ',')]
    pub fields: Vec<String>,
    #[command(flatten)]
    pub target: SnuPageTargetArgs,
}

#[derive(Subcommand, Debug)]
pub enum SnuCommands {
    /// Check whether the SN-Utils bridge and browser helper are connected
    CheckConnection(SnuCheckConnectionArgs),

    /// Get SN-Utils bridge instance info
    GetInstanceInfo(SnuTimeoutArgs),

    /// Wait for /token from SN-Utils and print the received browser session metadata
    WaitToken(SnuTimeoutArgs),

    /// Query ServiceNow records through the active SN-Utils browser session
    Query(SnuQueryArgs),

    /// Execute a server-side background script through the active SN-Utils browser session
    ExecuteBgScript {
        /// Path to a script file to execute
        #[arg(long, short = 'f', group = "script_source")]
        file: Option<String>,

        /// Inline script code to execute
        #[arg(long, short = 'c', group = "script_source")]
        code: Option<String>,

        /// Seconds to wait for helper/session/response
        #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
        timeout_secs: u64,
    },

    /// Create a record through the active SN-Utils browser session
    CreateRecord {
        /// Table name
        table: TableName,

        /// JSON object of field/value pairs for the new record (inline JSON, `@<file>`, or `-` for stdin)
        #[arg(long)]
        data: Option<String>,

        /// Application scope for the ACL/transaction context (sysparm_transaction_scope)
        #[arg(long)]
        scope: Option<String>,

        /// Seconds to wait for helper/session/response
        #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
        timeout_secs: u64,
    },

    /// Fetch a scoped application's artifacts/metadata (SN-Utils requestAppMeta)
    AppMeta(SnuAppMetaArgs),

    /// List available tables through the active SN-Utils browser session
    ListTables(SnuTimeoutArgs),

    /// Fetch a single record through the active SN-Utils browser session
    GetRecord(SnuGetRecordArgs),

    /// Update one or more fields through the active SN-Utils browser session
    UpdateRecord {
        /// Table name
        table: TableName,

        /// Record sys_id
        sys_id: SysId,

        /// JSON object of field/value pairs to update (inline JSON, `@<file>`, or `-` for stdin)
        #[arg(long, group = "update_source")]
        data: Option<String>,

        /// Single field name to update (use with --content; convenient for large values)
        #[arg(long, group = "update_source", requires = "content")]
        field: Option<String>,

        /// New content for the field named by --field
        #[arg(long, requires = "field")]
        content: Option<String>,

        /// Confirm the updated values by reading them back
        #[arg(long = "await")]
        await_confirmation: bool,

        /// Seconds to wait for helper/session/response
        #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
        timeout_secs: u64,
    },

    /// Delete a record through the active SN-Utils browser session
    DeleteRecord {
        /// Table name
        table: TableName,

        /// Record sys_id (single delete)
        #[arg(long, group = "delete_target")]
        sys_id: Option<SysId>,

        /// Encoded query (bulk delete)
        #[arg(long, group = "delete_target")]
        query: Option<String>,

        /// Required for bulk delete to confirm destructive intent
        #[arg(long)]
        confirm: bool,

        /// Maximum records to delete in bulk mode
        #[arg(long)]
        limit: Option<u32>,

        /// Preview without deleting
        #[arg(long)]
        dry_run: bool,

        /// Seconds to wait for helper/session/response
        #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
        timeout_secs: u64,
    },

    /// Fetch table UI metadata through the active SN-Utils browser session
    Schema(SnuSchemaArgs),

    /// Run an SN-Utils slash command in a ServiceNow browser tab
    Slash {
        /// Slash command, e.g. /tn or tn
        command: String,

        /// Browser tab URL pattern to target
        #[arg(long, default_value = "https://*.service-now.com/*")]
        url: String,

        /// Specific browser tab id to target
        #[arg(long)]
        tab_id: Option<u64>,

        /// Insert/show but do not auto-run the slash command
        #[arg(long)]
        no_auto_run: bool,

        /// Seconds to wait for helper/session/response
        #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
        timeout_secs: u64,
    },

    /// Browser tab operations through SN-Utils
    Tab(SnuTabArgs),

    /// Call ServiceNow REST endpoints through the browser session Agent API
    Rest(SnuRestArgs),

    /// Read or interact with a live ServiceNow browser page through the Agent API
    Page(SnuPageArgs),

    /// Agent API record metadata operations
    Records(SnuRecordsArgs),

    /// Switch or inspect browser session context through SN-Utils
    Context(SnuContextArgs),

    /// Capture a browser screenshot through SN-Utils
    Screenshot(SnuScreenshotArgs),

    /// Upload an attachment through the active SN-Utils browser session
    AttachmentUpload {
        /// Table name
        table: TableName,

        /// Record sys_id
        sys_id: SysId,

        /// Path to file to upload
        #[arg(long, short)]
        file: String,

        /// Content type override
        #[arg(long)]
        content_type: Option<String>,

        /// Seconds to wait for helper/session/response
        #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
        timeout_secs: u64,
    },

    /// Inspect or stop the auto-started SN-Utils broker
    Broker(SnuBrokerArgs),
}

#[derive(Args, Debug)]
pub struct SnuBrokerArgs {
    #[command(subcommand)]
    pub command: SnuBrokerCommands,
}

#[derive(Subcommand, Debug)]
pub enum SnuBrokerCommands {
    /// Show broker status
    Status,

    /// Stop the running broker
    Stop,

    /// Clear cached browser sessions from broker memory
    Clear {
        /// Clear only this instance (URL or host); omit to clear all instances
        #[arg(long)]
        instance: Option<String>,
    },

    /// Run the broker server process
    #[command(hide = true)]
    Serve,
}

#[derive(Args, Debug)]
pub struct SnuTabArgs {
    #[command(subcommand)]
    pub command: SnuTabCommands,
}

#[derive(Subcommand, Debug)]
pub enum SnuTabCommands {
    /// Activate a browser tab matching a URL pattern
    Activate {
        /// URL or browser extension match pattern
        url: String,

        /// Reload after activation
        #[arg(long)]
        reload: bool,

        /// Wait for page load completion
        #[arg(long)]
        wait_for_load: bool,

        /// Open the URL if no tab matches
        #[arg(long)]
        open_if_not_found: bool,

        /// Seconds to wait for helper/session/response
        #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
        timeout_secs: u64,
    },
}

#[derive(Args, Debug)]
pub struct SnuRestArgs {
    #[command(subcommand)]
    pub command: SnuRestCommands,
}

#[derive(Subcommand, Debug)]
pub enum SnuRestCommands {
    /// Send a GET request
    Get(SnuRestReadArgs),
    /// Send a POST request
    Post(SnuRestWriteArgs),
    /// Send a PUT request
    Put(SnuRestWriteArgs),
    /// Send a PATCH request
    Patch(SnuRestWriteArgs),
    /// Send a DELETE request
    Delete(SnuRestReadArgs),
}

#[derive(Args, Debug)]
pub struct SnuRestReadArgs {
    /// Instance-relative REST endpoint
    pub endpoint: String,
    /// Query parameter in key=value form; repeat for multiple unique keys
    #[arg(long = "query-param")]
    pub query_params: Vec<String>,
    /// Seconds to wait for helper/session/response
    #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
    pub timeout_secs: u64,
}

#[derive(Args, Debug)]
pub struct SnuRestWriteArgs {
    /// Instance-relative REST endpoint
    pub endpoint: String,
    /// JSON request body (inline JSON, `@<file>`, or `-` for stdin)
    #[arg(long)]
    pub data: Option<String>,
    /// Query parameter in key=value form; repeat for multiple unique keys
    #[arg(long = "query-param")]
    pub query_params: Vec<String>,
    /// Seconds to wait for helper/session/response
    #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
    pub timeout_secs: u64,
}

#[derive(Args, Debug)]
pub struct SnuPageArgs {
    #[command(subcommand)]
    pub command: SnuPageCommands,
}

#[derive(Subcommand, Debug)]
pub enum SnuPageCommands {
    /// Read fields and metadata from the active form
    FormState(SnuPageFormStateArgs),
    /// Set a field on the active form without submitting it
    SetField {
        field: String,
        value: String,
        /// Display value for reference fields
        #[arg(long)]
        display_value: Option<String>,
        #[command(flatten)]
        target: SnuPageTargetArgs,
    },
    /// Run a named UI action on the active form
    RunUiAction {
        /// UI action name; defaults to save
        #[arg(default_value = "save")]
        action_name: String,
        /// Do not suppress native alert/confirm dialogs
        #[arg(long)]
        no_suppress_dialogs: bool,
        #[command(flatten)]
        target: SnuPageTargetArgs,
    },
    /// Click an element matching a CSS selector
    Click {
        selector: String,
        /// Do not suppress native alert/confirm dialogs
        #[arg(long)]
        no_suppress_dialogs: bool,
        #[command(flatten)]
        target: SnuPageTargetArgs,
    },
    /// Navigate a ServiceNow tab, opening one when necessary
    Navigate {
        url: String,
        /// Specific tab to navigate
        #[arg(long)]
        tab_id: Option<u64>,
        /// Always open a new tab
        #[arg(long)]
        new_tab: bool,
        /// URL pattern used to find an existing ServiceNow tab
        #[arg(long, default_value = "https://*.service-now.com/*")]
        find_url: String,
        /// Return before the destination finishes loading
        #[arg(long)]
        no_wait_for_load: bool,
        /// Preserve dirty-form navigation guards
        #[arg(long)]
        keep_unsaved_guard: bool,
        /// Seconds to wait for helper/response
        #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
        timeout_secs: u64,
    },
}

#[derive(Args, Debug)]
pub struct SnuPageTargetArgs {
    /// Browser tab URL pattern to target
    #[arg(long, default_value = "https://*.service-now.com/*")]
    pub url: String,
    /// Specific browser tab id to target
    #[arg(long)]
    pub tab_id: Option<u64>,
    /// Seconds to wait for helper/response
    #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
    pub timeout_secs: u64,
}

#[derive(Args, Debug)]
pub struct SnuRecordsArgs {
    #[command(subcommand)]
    pub command: SnuRecordsCommands,
}

#[derive(Subcommand, Debug)]
pub enum SnuRecordsCommands {
    /// Fetch reference/parent choices from a table
    ParentOptions {
        table: TableName,
        /// Encoded query
        #[arg(long)]
        query: Option<String>,
        /// Comma-separated fields to return
        #[arg(long, default_value = "sys_id,name")]
        fields: String,
        /// Field the caller should treat as the option label
        #[arg(long, default_value = "name")]
        name_field: String,
        /// Maximum rows
        #[arg(long, default_value_t = 100)]
        limit: u32,
        /// Seconds to wait for helper/session/response
        #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
        timeout_secs: u64,
    },
}

#[derive(Args, Debug)]
pub struct SnuContextArgs {
    #[command(subcommand)]
    pub command: SnuContextCommands,
}

#[derive(Subcommand, Debug)]
pub enum SnuContextCommands {
    /// Get the current application scope and update set through the Agent API
    Get(SnuTimeoutArgs),

    /// Switch update set, application, or domain in the browser session
    Switch {
        /// Context type to switch
        #[arg(value_enum)]
        switch_type: SnuSwitchType,

        /// sys_id/app_id/domain value
        value: String,

        /// Do not reload a ServiceNow tab after switching
        #[arg(long)]
        no_reload_tab: bool,

        /// Browser tab URL pattern to reload
        #[arg(long, default_value = "https://*.service-now.com/*")]
        tab_url: String,

        /// Seconds to wait for helper/session/response
        #[arg(long, default_value_t = DEFAULT_SNU_TIMEOUT_SECS)]
        timeout_secs: u64,
    },
}

#[derive(Debug, Clone, clap::ValueEnum)]
pub enum SnuSwitchType {
    Updateset,
    Application,
    Domain,
}

impl SnuSwitchType {
    pub fn as_action_value(&self) -> &'static str {
        match self {
            Self::Updateset => "updateset",
            Self::Application => "application",
            Self::Domain => "domain",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::{Cli, Commands};
    use clap::{CommandFactory, Parser};

    #[test]
    fn test_snu_help_mentions_browser_helpers_and_background_scripts() {
        let help = Cli::command()
            .find_subcommand_mut("snu")
            .unwrap()
            .render_long_help()
            .to_string();
        assert!(help.contains("snow-cli snu check-connection"));
        assert!(help.contains("snu execute-bg-script"));
        // The after-help stays condensed; deep operational detail lives in the
        // book, which the help must point at.
        assert!(help.contains("https://ewatch.github.io/snow-cli/commands/snu.html"));
    }

    #[test]
    fn test_parse_snu_execute_bg_script() {
        let cli = Cli::parse_from([
            "snow-cli",
            "snu",
            "execute-bg-script",
            "--code",
            "gs.info('hi')",
        ]);

        match cli.command {
            Commands::Snu(args) => match args.command {
                SnuCommands::ExecuteBgScript { code, file, .. } => {
                    assert_eq!(code, Some("gs.info('hi')".to_string()));
                    assert_eq!(file, None);
                }
                _ => panic!("Expected Snu ExecuteBgScript command"),
            },
            _ => panic!("Expected Snu command"),
        }
    }

    #[test]
    fn test_parse_snu_check_connection() {
        let cli = Cli::parse_from(["snow-cli", "snu", "check-connection"]);

        match cli.command {
            Commands::Snu(args) => match args.command {
                SnuCommands::CheckConnection(SnuCheckConnectionArgs {
                    timeout_secs,
                    verify,
                }) => {
                    assert_eq!(timeout_secs, DEFAULT_SNU_CHECK_CONNECTION_TIMEOUT_SECS);
                    assert!(!verify);
                }
                _ => panic!("Expected Snu CheckConnection command"),
            },
            _ => panic!("Expected Snu command"),
        }
    }

    #[test]
    fn test_parse_snu_get_instance_info() {
        let cli = Cli::parse_from(["snow-cli", "snu", "get-instance-info"]);

        match cli.command {
            Commands::Snu(args) => match args.command {
                SnuCommands::GetInstanceInfo(SnuTimeoutArgs { timeout_secs }) => {
                    assert_eq!(timeout_secs, DEFAULT_SNU_TIMEOUT_SECS);
                }
                _ => panic!("Expected Snu GetInstanceInfo command"),
            },
            _ => panic!("Expected Snu command"),
        }
    }

    #[test]
    fn test_parse_snu_list_tables() {
        let cli = Cli::parse_from(["snow-cli", "snu", "list-tables"]);

        match cli.command {
            Commands::Snu(args) => match args.command {
                SnuCommands::ListTables(SnuTimeoutArgs { timeout_secs }) => {
                    assert_eq!(timeout_secs, DEFAULT_SNU_TIMEOUT_SECS);
                }
                _ => panic!("Expected Snu ListTables command"),
            },
            _ => panic!("Expected Snu command"),
        }
    }

    #[test]
    fn test_parse_snu_create_record() {
        let cli = Cli::parse_from([
            "snow-cli",
            "snu",
            "create-record",
            "incident",
            "--data",
            "{\"short_description\":\"hi\"}",
            "--scope",
            "x_app",
        ]);

        match cli.command {
            Commands::Snu(args) => match args.command {
                SnuCommands::CreateRecord {
                    table, data, scope, ..
                } => {
                    assert_eq!(table.as_str(), "incident");
                    assert_eq!(data.as_deref(), Some("{\"short_description\":\"hi\"}"));
                    assert_eq!(scope.as_deref(), Some("x_app"));
                }
                _ => panic!("Expected Snu CreateRecord command"),
            },
            _ => panic!("Expected Snu command"),
        }
    }

    #[test]
    fn test_parse_snu_app_meta() {
        let cli = Cli::parse_from(["snow-cli", "snu", "app-meta", "x_my_app"]);

        match cli.command {
            Commands::Snu(args) => match args.command {
                SnuCommands::AppMeta(SnuAppMetaArgs {
                    app_id,
                    timeout_secs,
                }) => {
                    assert_eq!(app_id, "x_my_app");
                    assert_eq!(timeout_secs, DEFAULT_SNU_TIMEOUT_SECS);
                }
                _ => panic!("Expected Snu AppMeta command"),
            },
            _ => panic!("Expected Snu command"),
        }
    }

    #[test]
    fn test_parse_snu_get_record() {
        let cli = Cli::parse_from([
            "snow-cli",
            "snu",
            "get-record",
            "incident",
            "6816f79cc0a8016401c5a33be04be441",
            "--fields",
            "sys_id,number",
        ]);

        match cli.command {
            Commands::Snu(args) => match args.command {
                SnuCommands::GetRecord(SnuGetRecordArgs {
                    table,
                    sys_id,
                    fields,
                    ..
                }) => {
                    assert_eq!(table.as_str(), "incident");
                    assert_eq!(sys_id.as_str(), "6816f79cc0a8016401c5a33be04be441");
                    assert_eq!(fields, Some("sys_id,number".to_string()));
                }
                _ => panic!("Expected Snu GetRecord command"),
            },
            _ => panic!("Expected Snu command"),
        }
    }

    #[test]
    fn test_parse_snu_update_record_with_data() {
        let cli = Cli::parse_from([
            "snow-cli",
            "snu",
            "update-record",
            "sp_widget",
            "6816f79cc0a8016401c5a33be04be441",
            "--data",
            "{\"script\":\"gs.info('x')\",\"css\":\".a{}\"}",
        ]);

        match cli.command {
            Commands::Snu(args) => match args.command {
                SnuCommands::UpdateRecord {
                    table,
                    sys_id,
                    data,
                    field,
                    content,
                    await_confirmation,
                    ..
                } => {
                    assert_eq!(table.as_str(), "sp_widget");
                    assert_eq!(sys_id.as_str(), "6816f79cc0a8016401c5a33be04be441");
                    assert_eq!(
                        data.as_deref(),
                        Some("{\"script\":\"gs.info('x')\",\"css\":\".a{}\"}")
                    );
                    assert_eq!(field, None);
                    assert_eq!(content, None);
                    assert!(!await_confirmation);
                }
                _ => panic!("Expected Snu UpdateRecord command"),
            },
            _ => panic!("Expected Snu command"),
        }
    }

    #[test]
    fn test_parse_snu_update_record_single_field() {
        let cli = Cli::parse_from([
            "snow-cli",
            "snu",
            "update-record",
            "incident",
            "6816f79cc0a8016401c5a33be04be441",
            "--field",
            "state",
            "--content",
            "2",
        ]);

        match cli.command {
            Commands::Snu(args) => match args.command {
                SnuCommands::UpdateRecord {
                    field,
                    content,
                    data,
                    ..
                } => {
                    assert_eq!(field.as_deref(), Some("state"));
                    assert_eq!(content.as_deref(), Some("2"));
                    assert_eq!(data, None);
                }
                _ => panic!("Expected Snu UpdateRecord command"),
            },
            _ => panic!("Expected Snu command"),
        }
    }

    #[test]
    fn test_parse_snu_rest_patch() {
        let cli = Cli::parse_from([
            "snow-cli",
            "snu",
            "rest",
            "patch",
            "/api/now/table/incident/abc",
            "--data",
            "{\"state\":\"2\"}",
            "--query-param",
            "sysparm_fields=sys_id,state",
        ]);

        match cli.command {
            Commands::Snu(args) => match args.command {
                SnuCommands::Rest(rest) => match rest.command {
                    SnuRestCommands::Patch(request) => {
                        assert_eq!(request.endpoint, "/api/now/table/incident/abc");
                        assert_eq!(request.data.as_deref(), Some("{\"state\":\"2\"}"));
                        assert_eq!(request.query_params, ["sysparm_fields=sys_id,state"]);
                    }
                    _ => panic!("Expected Snu Rest Patch command"),
                },
                _ => panic!("Expected Snu Rest command"),
            },
            _ => panic!("Expected Snu command"),
        }
    }

    #[test]
    fn test_parse_snu_page_form_state() {
        let cli = Cli::parse_from([
            "snow-cli",
            "snu",
            "page",
            "form-state",
            "--fields",
            "number,state",
            "--tab-id",
            "42",
        ]);

        match cli.command {
            Commands::Snu(args) => match args.command {
                SnuCommands::Page(page) => match page.command {
                    SnuPageCommands::FormState(SnuPageFormStateArgs { fields, target }) => {
                        assert_eq!(fields, ["number", "state"]);
                        assert_eq!(target.tab_id, Some(42));
                    }
                    _ => panic!("Expected Snu Page FormState command"),
                },
                _ => panic!("Expected Snu Page command"),
            },
            _ => panic!("Expected Snu command"),
        }
    }

    #[test]
    fn test_parse_snu_context_get() {
        let cli = Cli::parse_from(["snow-cli", "snu", "context", "get"]);

        match cli.command {
            Commands::Snu(args) => match args.command {
                SnuCommands::Context(context) => match context.command {
                    SnuContextCommands::Get(SnuTimeoutArgs { timeout_secs }) => {
                        assert_eq!(timeout_secs, DEFAULT_SNU_TIMEOUT_SECS);
                    }
                    _ => panic!("Expected Snu Context Get command"),
                },
                _ => panic!("Expected Snu Context command"),
            },
            _ => panic!("Expected Snu command"),
        }
    }

    #[test]
    fn test_parse_snu_update_record_data_and_field_conflict() {
        let result = Cli::try_parse_from([
            "snow-cli",
            "snu",
            "update-record",
            "incident",
            "6816f79cc0a8016401c5a33be04be441",
            "--data",
            "{\"state\":\"2\"}",
            "--field",
            "state",
            "--content",
            "2",
        ]);
        assert!(
            result.is_err(),
            "--data and --field must be mutually exclusive"
        );
    }

    #[test]
    fn test_snu_rejects_query_injection_in_sys_id_and_invalid_table_or_order_by() {
        assert!(
            Cli::try_parse_from([
                "snow-cli",
                "snu",
                "get-record",
                "incident",
                "6816f79cc0a8016401c5a33be04be441^ORactive=true",
            ])
            .is_err()
        );
        assert!(
            Cli::try_parse_from([
                "snow-cli",
                "snu",
                "delete-record",
                "incident",
                "--sys-id",
                "not-a-valid-sys-id",
            ])
            .is_err()
        );
        assert!(Cli::try_parse_from(["snow-cli", "snu", "query", "incident/../sys_user"]).is_err());
        assert!(
            Cli::try_parse_from([
                "snow-cli",
                "snu",
                "query",
                "incident",
                "--order-by",
                "number^ORactive=true",
            ])
            .is_err()
        );
    }
}
