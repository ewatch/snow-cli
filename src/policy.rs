use std::sync::atomic::{AtomicU8, Ordering};

use http::Method;
use thiserror::Error;

use crate::cli::args::{
    ApiCommands, AttachmentCommands, AuthCommands, CodesearchCommands, Commands, ConfigCommands,
    DataCommands, ImportSetCommands, ProfileSdkCommands, ProfileStorageCommands, ScopeCommands,
    ScriptCommands, SeedCommands, SkillCommands, SnuBrokerCommands, SnuCommands,
    SnuContextCommands, SnuPageCommands, SnuRestCommands, TableCommands,
};

static ACTIVE_POLICY_MODE: AtomicU8 = AtomicU8::new(PolicyMode::FullAccess as u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PolicyMode {
    FullAccess = 0,
    ReadOnly = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExecutionPolicy {
    mode: PolicyMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandCapability {
    RemoteRead,
    RemoteWrite,
    RawApiRead,
    RawApiWrite,
    CredentialExport,
    LocalConfigRead,
    LocalConfigWrite,
    LocalCredentialRead,
    LocalCredentialWrite,
    LocalFileWrite,
    Unknown,
}

impl CommandCapability {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RemoteRead => "remote_read",
            Self::RemoteWrite => "remote_write",
            Self::RawApiRead => "raw_api_read",
            Self::RawApiWrite => "raw_api_write",
            Self::CredentialExport => "credential_export",
            Self::LocalConfigRead => "local_config_read",
            Self::LocalConfigWrite => "local_config_write",
            Self::LocalCredentialRead => "local_credential_read",
            Self::LocalCredentialWrite => "local_credential_write",
            Self::LocalFileWrite => "local_file_write",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyDecision {
    Allow,
    Deny {
        command: &'static str,
        capability: CommandCapability,
        reason: &'static str,
    },
}

#[derive(Debug, Error)]
#[error("Policy denied {operation}: {reason}")]
pub struct PolicyError {
    pub operation: String,
    pub mode: PolicyMode,
    pub capability: CommandCapability,
    pub reason: String,
}

impl PolicyError {
    pub fn code(&self) -> &'static str {
        "POLICY_DENIED"
    }
}

impl ExecutionPolicy {
    pub const fn full_access() -> Self {
        Self {
            mode: PolicyMode::FullAccess,
        }
    }

    pub const fn read_only() -> Self {
        Self {
            mode: PolicyMode::ReadOnly,
        }
    }

    pub const fn mode(self) -> PolicyMode {
        self.mode
    }

    pub fn ensure_command_allowed(&self, command: &Commands) -> Result<(), PolicyError> {
        match self.decision_for_command(command) {
            PolicyDecision::Allow => Ok(()),
            PolicyDecision::Deny {
                command,
                capability,
                reason,
            } => Err(PolicyError {
                operation: command.to_string(),
                mode: self.mode,
                capability,
                reason: reason.to_string(),
            }),
        }
    }

    pub fn ensure_request_allowed(&self, method: &Method, path: &str) -> Result<(), PolicyError> {
        if self.mode == PolicyMode::FullAccess || method == Method::GET {
            // `api get` and other GET requests are allowed in read-only mode by
            // normal HTTP/API semantics. A custom endpoint that mutates on GET is
            // considered a bad API design; pair read-only mode with read-only
            // ServiceNow credentials for stronger guarantees.
            return Ok(());
        }

        Err(PolicyError {
            operation: format!("HTTP {method} {path}"),
            mode: self.mode,
            capability: CommandCapability::RemoteWrite,
            reason: "read-only policy permits HTTP GET requests only".to_string(),
        })
    }

    pub fn ensure_raw_api_headers_allowed(
        &self,
        method: &Method,
        extra_headers: &[(String, String)],
    ) -> Result<(), PolicyError> {
        if self.mode != PolicyMode::ReadOnly || method != Method::GET {
            return Ok(());
        }

        let has_method_override = extra_headers.iter().any(|(name, _)| {
            matches!(
                name.trim().to_ascii_lowercase().as_str(),
                "x-http-method-override" | "x-method-override" | "x-http-method"
            )
        });

        if has_method_override {
            return Err(PolicyError {
                operation: "api get".to_string(),
                mode: PolicyMode::ReadOnly,
                capability: CommandCapability::RawApiWrite,
                reason: "read-only policy does not allow method override headers on api get"
                    .to_string(),
            });
        }

        Ok(())
    }

    pub fn decision_for_command(&self, command: &Commands) -> PolicyDecision {
        if self.mode == PolicyMode::FullAccess {
            return PolicyDecision::Allow;
        }

        read_only_command_decision(command)
    }
}

pub fn set_active_policy(policy: ExecutionPolicy) {
    ACTIVE_POLICY_MODE.store(policy.mode as u8, Ordering::SeqCst);
}

pub fn active_policy() -> ExecutionPolicy {
    match ACTIVE_POLICY_MODE.load(Ordering::SeqCst) {
        1 => ExecutionPolicy::read_only(),
        _ => ExecutionPolicy::full_access(),
    }
}

fn read_only_command_decision(command: &Commands) -> PolicyDecision {
    match command {
        // Profile management writes local configuration (`~/.servicenow/config.toml`)
        // and never mutates the remote ServiceNow instance, so it is permitted in
        // read-only mode. This lets snow-cli-ro be used standalone to add, edit, and
        // select the profiles it reads from.
        //
        // The now-sdk *export* commands are the exception: they read a stored
        // password from the OS keychain and write it, in plaintext, into the
        // now-sdk alias store on disk. That materializes a reusable, write-capable
        // credential a full client could replay — the same risk that keeps
        // `auth token` denied — so export stays blocked. Import is the inbound
        // direction (now-sdk store -> keychain) and remains allowed.
        Commands::Profile(args) => match &args.command {
            ConfigCommands::ExportNowSdk { .. } => deny(
                "profile export-now-sdk",
                CommandCapability::CredentialExport,
                "read-only policy does not allow exporting reusable credentials to the now-sdk store",
            ),
            ConfigCommands::Sdk(sdk_args) => match &sdk_args.command {
                ProfileSdkCommands::Export { .. } => deny(
                    "profile sdk export",
                    CommandCapability::CredentialExport,
                    "read-only policy does not allow exporting reusable credentials to the now-sdk store",
                ),
                ProfileSdkCommands::List | ProfileSdkCommands::Import(_) => PolicyDecision::Allow,
            },
            ConfigCommands::Storage(storage_args) => match &storage_args.command {
                ProfileStorageCommands::Status => PolicyDecision::Allow,
                ProfileStorageCommands::Set { .. } => deny(
                    "profile storage set",
                    CommandCapability::CredentialExport,
                    "read-only policy does not allow changing credential storage backends or exporting vault keys",
                ),
                ProfileStorageCommands::Migrate { .. } => deny(
                    "profile storage migrate",
                    CommandCapability::LocalCredentialWrite,
                    "read-only policy does not allow migrating or deleting legacy keychain credentials",
                ),
            },
            _ => PolicyDecision::Allow,
        },
        Commands::Auth(args) => match &args.command {
            // Exporting a login credential into the on-disk now-sdk store
            // materializes a reusable, write-capable credential just like
            // `profile export-now-sdk`, so it is denied under read-only policy.
            AuthCommands::Login {
                also_now_sdk: true, ..
            } => deny(
                "auth login --also-now-sdk",
                CommandCapability::CredentialExport,
                "read-only policy does not allow exporting reusable credentials to the now-sdk store",
            ),
            // login/logout only write local credentials (OS keychain / config) and do
            // not grant any additional remote access beyond what the credentials' own
            // ServiceNow ACLs allow. They are permitted so snow-cli-ro can bootstrap
            // authentication on its own.
            AuthCommands::Status(_)
            | AuthCommands::Login {
                also_now_sdk: false,
                ..
            }
            | AuthCommands::Logout => PolicyDecision::Allow,
            // `auth token` exports a reusable credential/bearer token that could be
            // replayed by a full client to perform writes, so it stays denied.
            AuthCommands::Token { .. } => deny(
                "auth token",
                CommandCapability::CredentialExport,
                "read-only policy does not allow exporting reusable credentials",
            ),
        },
        Commands::Domain(args) => match &args.command {
            crate::cli::args::DomainCommands::Table {
                counts: Some(crate::cli::args::DomainCountScope::All),
                ..
            } => deny(
                "domain table --counts all",
                CommandCapability::RemoteWrite,
                "read-only policy does not allow background script execution",
            ),
            _ => PolicyDecision::Allow,
        },
        Commands::Session(args) => match &args.command {
            crate::cli::args::SessionCommands::Show
            | crate::cli::args::SessionCommands::Options(_)
            | crate::cli::args::SessionCommands::Attach(_)
            | crate::cli::args::SessionCommands::Forget => PolicyDecision::Allow,
            crate::cli::args::SessionCommands::Switch { .. }
            | crate::cli::args::SessionCommands::Login { .. } => deny(
                "session switch/login",
                CommandCapability::RemoteWrite,
                "Native session switching and login change remote session state",
            ),
        },
        Commands::Table(args) => match &args.command {
            TableCommands::List(_)
            | TableCommands::Get(_)
            | TableCommands::Schema(_)
            | TableCommands::Find(_)
            | TableCommands::Choices(_)
            | TableCommands::Stats(_) => PolicyDecision::Allow,
            TableCommands::Create { .. }
            | TableCommands::Update { .. }
            | TableCommands::Delete { .. } => deny(
                "table write",
                CommandCapability::RemoteWrite,
                "read-only policy does not allow table mutations",
            ),
        },
        Commands::Data(args) => match &args.command {
            DataCommands::Export(_)
            | DataCommands::ExportPackage(_)
            | DataCommands::Validate(_) => PolicyDecision::Allow,
            DataCommands::Import { .. } => deny(
                "data import",
                CommandCapability::RemoteWrite,
                "read-only policy does not allow data import",
            ),
        },
        Commands::Seed(args) => match &args.command {
            SeedCommands::Plan(_) => PolicyDecision::Allow,
            SeedCommands::Apply { .. } | SeedCommands::Cleanup { .. } => deny(
                "seed apply/cleanup",
                CommandCapability::RemoteWrite,
                "read-only policy does not allow seed mutations or cleanup deletes",
            ),
        },
        Commands::Scope(args) => match &args.command {
            ScopeCommands::List(_) | ScopeCommands::Inspect(_) | ScopeCommands::Inventory(_) => {
                PolicyDecision::Allow
            }
            ScopeCommands::MoveFile { .. } => deny(
                "scope move-file",
                CommandCapability::RemoteWrite,
                "read-only policy does not allow moving application files between scopes",
            ),
        },
        Commands::Attachment(args) => match &args.command {
            AttachmentCommands::List(_) | AttachmentCommands::Download(_) => PolicyDecision::Allow,
            AttachmentCommands::Upload { .. } => deny(
                "attachment upload",
                CommandCapability::RemoteWrite,
                "read-only policy does not allow attachment uploads",
            ),
        },
        Commands::ImportSet(args) => match &args.command {
            ImportSetCommands::Load { .. } | ImportSetCommands::Transform { .. } => deny(
                "import-set",
                CommandCapability::RemoteWrite,
                "read-only policy does not allow import set operations",
            ),
        },
        Commands::Api(args) => match &args.command {
            ApiCommands::Get(_) | ApiCommands::Poll(_) => PolicyDecision::Allow,
            ApiCommands::Post { .. } | ApiCommands::Put { .. } | ApiCommands::Delete { .. } => {
                deny(
                    "api write",
                    CommandCapability::RawApiWrite,
                    "read-only policy allows raw API GET only",
                )
            }
        },
        Commands::Graphql(_) => deny(
            "graphql",
            CommandCapability::RemoteWrite,
            "read-only policy does not allow GraphQL because documents may contain mutations and the endpoint requires POST",
        ),
        Commands::Script(args) => match &args.command {
            ScriptCommands::Run { .. } => deny(
                "script run",
                CommandCapability::RemoteWrite,
                "read-only policy does not allow background script execution",
            ),
        },
        Commands::Codesearch(args) => match &args.command {
            CodesearchCommands::Search { .. } => PolicyDecision::Allow,
        },
        // Reads sys_script_include through the Table API only.
        Commands::Include(args) => match &args.command {
            crate::cli::args::IncludeCommands::Show { .. } => PolicyDecision::Allow,
        },
        // Reads sys_hub_flow and its component tables through the Table API only.
        Commands::Flow(args) => match &args.command {
            crate::cli::args::FlowCommands::Show { .. } => PolicyDecision::Allow,
        },
        Commands::Snu(args) => match &args.command {
            SnuCommands::CheckConnection(_)
            | SnuCommands::GetInstanceInfo(_)
            | SnuCommands::WaitToken(_)
            | SnuCommands::ListTables(_)
            | SnuCommands::GetRecord(_)
            | SnuCommands::AppMeta(_)
            | SnuCommands::Query(_)
            | SnuCommands::Schema(_)
            | SnuCommands::Records(_)
            | SnuCommands::Screenshot(_) => PolicyDecision::Allow,
            SnuCommands::Slash { .. } => deny(
                "snu slash",
                CommandCapability::RemoteWrite,
                "read-only policy does not allow executing SN-Utils slash commands",
            ),
            SnuCommands::Tab(_) => deny(
                "snu tab",
                CommandCapability::RemoteWrite,
                "read-only policy does not allow browser tab manipulation through SN-Utils",
            ),
            SnuCommands::Broker(broker_args) => match &broker_args.command {
                // `serve` is an internal hidden relay spawned on cold start so
                // read-only `snow-cli-ro snu ...` commands work without a
                // pre-existing broker; write enforcement stays in this policy.
                SnuBrokerCommands::Status | SnuBrokerCommands::Serve => PolicyDecision::Allow,
                SnuBrokerCommands::Stop | SnuBrokerCommands::Clear { .. } => deny(
                    "snu broker mutation",
                    CommandCapability::LocalConfigWrite,
                    "read-only policy allows SN-Utils broker status only",
                ),
            },
            SnuCommands::Rest(rest_args) => match &rest_args.command {
                SnuRestCommands::Get(_) => PolicyDecision::Allow,
                SnuRestCommands::Post(_)
                | SnuRestCommands::Put(_)
                | SnuRestCommands::Patch(_)
                | SnuRestCommands::Delete(_) => deny(
                    "snu rest write",
                    CommandCapability::RawApiWrite,
                    "read-only policy allows SN-Utils Agent API REST GET only",
                ),
            },
            SnuCommands::Page(page_args) => match &page_args.command {
                SnuPageCommands::FormState(_) => PolicyDecision::Allow,
                SnuPageCommands::SetField { .. }
                | SnuPageCommands::RunUiAction { .. }
                | SnuPageCommands::Click { .. }
                | SnuPageCommands::Navigate { .. } => deny(
                    "snu page mutation",
                    CommandCapability::RemoteWrite,
                    "read-only policy allows form-state reads only",
                ),
            },
            SnuCommands::UpdateRecord { .. } => deny(
                "snu update-record",
                CommandCapability::RemoteWrite,
                "read-only policy does not allow record updates through SN-Utils",
            ),
            SnuCommands::CreateRecord { .. } => deny(
                "snu create-record",
                CommandCapability::RemoteWrite,
                "read-only policy does not allow record creation through SN-Utils",
            ),
            SnuCommands::DeleteRecord { .. } => deny(
                "snu delete-record",
                CommandCapability::RemoteWrite,
                "read-only policy does not allow record deletion through SN-Utils",
            ),
            SnuCommands::ExecuteBgScript { .. } => deny(
                "snu execute-bg-script",
                CommandCapability::RemoteWrite,
                "read-only policy does not allow background script execution through SN-Utils",
            ),
            SnuCommands::Context(context_args) => match &context_args.command {
                SnuContextCommands::Get(_) => PolicyDecision::Allow,
                SnuContextCommands::Switch { .. } => deny(
                    "snu context switch",
                    CommandCapability::RemoteWrite,
                    "read-only policy does not allow switching browser session context",
                ),
            },
            SnuCommands::AttachmentUpload { .. } => deny(
                "snu attachment upload",
                CommandCapability::RemoteWrite,
                "read-only policy does not allow attachment uploads",
            ),
        },
        Commands::Skill(args) => match &args.command {
            SkillCommands::Install { .. } | SkillCommands::Uninstall { .. } => {
                PolicyDecision::Allow
            }
        },
        Commands::Completions { .. } => PolicyDecision::Allow,
    }
}

fn deny(
    command: &'static str,
    capability: CommandCapability,
    reason: &'static str,
) -> PolicyDecision {
    PolicyDecision::Deny {
        command,
        capability,
        reason,
    }
}

/// Look up the read-only policy capability and reason for a canonical full-CLI
/// subcommand path (for example `&["auth", "token"]` or `&["table", "delete"]`).
///
/// Used by `cli::parse_error` so `snow-cli-ro` reports the true policy reason
/// when rejecting a command that exists only in `snow-cli`, and verified for
/// parity against `ReadOnlyCli` and `Cli`.
pub fn read_only_denial_for_path(path: &[&str]) -> Option<(CommandCapability, &'static str)> {
    match path {
        ["profile", "export-now-sdk"] | ["profile", "sdk", "export"] => Some((
            CommandCapability::CredentialExport,
            "exports reusable credentials to the now-sdk store",
        )),
        ["profile", "storage", "set"] => Some((
            CommandCapability::CredentialExport,
            "changes credential storage backends or exports vault keys",
        )),
        ["profile", "storage", "migrate"] => Some((
            CommandCapability::LocalCredentialWrite,
            "migrates or deletes legacy keychain credentials",
        )),
        ["auth", "token"] => Some((
            CommandCapability::CredentialExport,
            "exports reusable credentials",
        )),
        ["session", "switch"] | ["session", "login"] => Some((
            CommandCapability::RemoteWrite,
            "changes remote session state",
        )),
        ["table", "create"] | ["table", "update"] | ["table", "delete"] => Some((
            CommandCapability::RemoteWrite,
            "mutates ServiceNow table records",
        )),
        ["data", "import"] => Some((
            CommandCapability::RemoteWrite,
            "imports data into ServiceNow",
        )),
        ["seed", "apply"] | ["seed", "cleanup"] => Some((
            CommandCapability::RemoteWrite,
            "creates or deletes seeded records",
        )),
        ["scope", "move-file"] => Some((
            CommandCapability::RemoteWrite,
            "moves application files between scopes",
        )),
        ["attachment", "upload"] => Some((
            CommandCapability::RemoteWrite,
            "uploads attachments to ServiceNow",
        )),
        ["import-set"] | ["import-set", "load"] | ["import-set", "transform"] => Some((
            CommandCapability::RemoteWrite,
            "mutates ServiceNow via import sets",
        )),
        ["api", "post"] | ["api", "put"] | ["api", "delete"] => Some((
            CommandCapability::RawApiWrite,
            "sends a non-GET raw API request",
        )),
        ["graphql"] => Some((
            CommandCapability::RemoteWrite,
            "uses POST and may execute GraphQL mutations",
        )),
        ["script"] | ["script", "run"] => Some((
            CommandCapability::RemoteWrite,
            "executes server-side background scripts",
        )),
        ["snu", "slash"] => Some((
            CommandCapability::RemoteWrite,
            "executes SN-Utils slash commands",
        )),
        ["snu", "tab"] | ["snu", "tab", "activate"] => Some((
            CommandCapability::RemoteWrite,
            "manipulates browser tabs through SN-Utils",
        )),
        ["snu", "broker", "stop"] | ["snu", "broker", "clear"] => Some((
            CommandCapability::LocalConfigWrite,
            "mutates or controls the local SN-Utils broker",
        )),
        ["snu", "rest", "post"]
        | ["snu", "rest", "put"]
        | ["snu", "rest", "patch"]
        | ["snu", "rest", "delete"] => Some((
            CommandCapability::RawApiWrite,
            "sends a non-GET Agent API REST request",
        )),
        ["snu", "page", "set-field"]
        | ["snu", "page", "run-ui-action"]
        | ["snu", "page", "click"]
        | ["snu", "page", "navigate"] => Some((
            CommandCapability::RemoteWrite,
            "modifies or navigates a live ServiceNow page",
        )),
        ["snu", "update-record"]
        | ["snu", "create-record"]
        | ["snu", "delete-record"]
        | ["snu", "execute-bg-script"]
        | ["snu", "context", "switch"]
        | ["snu", "attachment-upload"] => Some((
            CommandCapability::RemoteWrite,
            "mutates ServiceNow through SN-Utils",
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::*;
    use clap_complete::Shell;

    fn policy() -> ExecutionPolicy {
        ExecutionPolicy::read_only()
    }

    fn assert_allowed(command: Commands) {
        assert_eq!(
            policy().decision_for_command(&command),
            PolicyDecision::Allow
        );
    }

    fn assert_denied(command: Commands) {
        assert!(matches!(
            policy().decision_for_command(&command),
            PolicyDecision::Deny { .. }
        ));
    }

    #[test]
    fn read_only_allows_expected_commands() {
        assert_allowed(Commands::Profile(ConfigArgs {
            command: ConfigCommands::ListProfiles,
        }));
        assert_allowed(Commands::Profile(ConfigArgs {
            command: ConfigCommands::Sdk(ProfileSdkArgs {
                command: ProfileSdkCommands::List,
            }),
        }));
        assert_allowed(Commands::Profile(ConfigArgs {
            command: ConfigCommands::Storage(ProfileStorageArgs {
                command: ProfileStorageCommands::Status,
            }),
        }));
        assert_allowed(Commands::Auth(AuthArgs {
            command: AuthCommands::Status(AuthStatusArgs { verify: true }),
        }));
        assert_allowed(Commands::Table(TableArgs {
            command: TableCommands::List(TableListArgs {
                domain: None,
                domain_read: Default::default(),
                table: "incident".parse().unwrap(),
                query: None,
                fields: None,
                limit: Some(1),
                offset: 0,
                all: false,
                order_by: None,
                full: false,
                preview: false,
                read: Default::default(),
            }),
        }));
        assert_allowed(Commands::Table(TableArgs {
            command: TableCommands::Get(TableGetArgs {
                domain_read: Default::default(),
                table: "incident".parse().unwrap(),
                record: "6816f79cc0a8016401c5a33be04be441".parse().unwrap(),
                fields: None,
                lookup: Default::default(),
                full: false,
                preview: false,
                read: Default::default(),
            }),
        }));
        assert_allowed(Commands::Table(TableArgs {
            command: TableCommands::Schema(TableSchemaArgs {
                table: "incident".parse().unwrap(),
                extended: false,
                own_only: false,
                include_inherited: false,
            }),
        }));
        assert_allowed(Commands::Table(TableArgs {
            command: TableCommands::Find(TableFindArgs {
                text: vec!["flow".parse().unwrap()],
                limit: None,
                offset: 0,
                all: false,
            }),
        }));
        assert_allowed(Commands::Table(TableArgs {
            command: TableCommands::Choices(TableChoicesArgs {
                table: "incident".parse().unwrap(),
                field: None,
                language: "en".parse().unwrap(),
            }),
        }));
        assert_allowed(Commands::Table(TableArgs {
            command: TableCommands::Stats(TableStatsArgs {
                domain: None,
                table: "incident".parse().unwrap(),
                query: None,
                group_by: Some("state".to_string()),
                avg: None,
                min: None,
                max: None,
                sum: None,
                having: None,
                display_value: None,
                check_fields: None,
            }),
        }));
        assert_allowed(Commands::Api(ApiArgs {
            command: ApiCommands::Get(ApiGetArgs {
                path: "/api/now/table/incident".to_string(),
                header: vec![],
            }),
        }));
        assert_allowed(Commands::Codesearch(CodesearchArgs {
            command: CodesearchCommands::Search {
                query: "foo".to_string(),
                source_table: None,
                scope: None,
                limit: 10,
                current_scope: false,
                search_group: "sn_devstudio.Studio Search Group".to_string(),
                full: false,
                preview: false,
            },
        }));
        assert_allowed(Commands::Flow(crate::cli::args::FlowArgs {
            command: crate::cli::args::FlowCommands::Show {
                flow: "change__normal__authorize".parse().unwrap(),
            },
        }));
        assert_allowed(Commands::Completions { shell: Shell::Bash });
    }

    #[test]
    fn read_only_allows_snu_read_commands() {
        assert_allowed(Commands::Snu(SnuArgs {
            command: SnuCommands::CheckConnection(SnuCheckConnectionArgs {
                timeout_secs: 1,
                verify: false,
            }),
        }));
        assert_allowed(Commands::Snu(SnuArgs {
            command: SnuCommands::GetInstanceInfo(SnuTimeoutArgs { timeout_secs: 1 }),
        }));
        assert_allowed(Commands::Snu(SnuArgs {
            command: SnuCommands::WaitToken(SnuTimeoutArgs { timeout_secs: 1 }),
        }));
        assert_allowed(Commands::Snu(SnuArgs {
            command: SnuCommands::ListTables(SnuTimeoutArgs { timeout_secs: 1 }),
        }));
        assert_allowed(Commands::Snu(SnuArgs {
            command: SnuCommands::GetRecord(SnuGetRecordArgs {
                table: "incident".parse().unwrap(),
                sys_id: "6816f79cc0a8016401c5a33be04be441".parse().unwrap(),
                fields: None,
                timeout_secs: 1,
            }),
        }));
        assert_allowed(Commands::Snu(SnuArgs {
            command: SnuCommands::Query(SnuQueryArgs {
                table: "incident".parse().unwrap(),
                query: None,
                fields: "sys_id".to_string(),
                limit: 10,
                order_by: None,
                timeout_secs: 1,
            }),
        }));
        assert_allowed(Commands::Snu(SnuArgs {
            command: SnuCommands::Schema(SnuSchemaArgs {
                table: "incident".parse().unwrap(),
                timeout_secs: 1,
            }),
        }));
        assert_allowed(Commands::Snu(SnuArgs {
            command: SnuCommands::Screenshot(SnuScreenshotArgs {
                url: None,
                tab_id: None,
                out_path: None,
                timeout_secs: 1,
            }),
        }));
        assert_allowed(Commands::Snu(SnuArgs {
            command: SnuCommands::Context(SnuContextArgs {
                command: SnuContextCommands::Get(SnuTimeoutArgs { timeout_secs: 1 }),
            }),
        }));
        assert_allowed(Commands::Snu(SnuArgs {
            command: SnuCommands::Rest(SnuRestArgs {
                command: SnuRestCommands::Get(SnuRestReadArgs {
                    endpoint: "/api/now/table/incident".to_string(),
                    query_params: Vec::new(),
                    timeout_secs: 1,
                }),
            }),
        }));
        assert_allowed(Commands::Snu(SnuArgs {
            command: SnuCommands::Page(SnuPageArgs {
                command: SnuPageCommands::FormState(SnuPageFormStateArgs {
                    fields: vec!["number".to_string()],
                    target: SnuPageTargetArgs {
                        url: "https://*.service-now.com/*".to_string(),
                        tab_id: None,
                        timeout_secs: 1,
                    },
                }),
            }),
        }));
    }

    #[test]
    fn read_only_denies_snu_mutating_commands() {
        assert_denied(Commands::Snu(SnuArgs {
            command: SnuCommands::UpdateRecord {
                table: "incident".parse().unwrap(),
                sys_id: "6816f79cc0a8016401c5a33be04be441".parse().unwrap(),
                data: None,
                field: Some("state".to_string()),
                content: Some("2".to_string()),
                await_confirmation: false,
                timeout_secs: 1,
            },
        }));
        assert_denied(Commands::Snu(SnuArgs {
            command: SnuCommands::DeleteRecord {
                table: "incident".parse().unwrap(),
                sys_id: Some("6816f79cc0a8016401c5a33be04be441".parse().unwrap()),
                query: None,
                confirm: false,
                limit: None,
                dry_run: false,
                timeout_secs: 1,
            },
        }));
        assert_denied(Commands::Snu(SnuArgs {
            command: SnuCommands::ExecuteBgScript {
                file: None,
                code: Some("gs.info('x')".to_string()),
                timeout_secs: 1,
            },
        }));
        assert_denied(Commands::Snu(SnuArgs {
            command: SnuCommands::Rest(SnuRestArgs {
                command: SnuRestCommands::Patch(SnuRestWriteArgs {
                    endpoint: "/api/now/table/incident/abc".to_string(),
                    data: Some("{}".to_string()),
                    query_params: Vec::new(),
                    timeout_secs: 1,
                }),
            }),
        }));
        assert_denied(Commands::Snu(SnuArgs {
            command: SnuCommands::Page(SnuPageArgs {
                command: SnuPageCommands::SetField {
                    field: "state".to_string(),
                    value: "2".to_string(),
                    display_value: None,
                    target: SnuPageTargetArgs {
                        url: "https://*.service-now.com/*".to_string(),
                        tab_id: None,
                        timeout_secs: 1,
                    },
                },
            }),
        }));
        assert_denied(Commands::Snu(SnuArgs {
            command: SnuCommands::Slash {
                command: "/tn".to_string(),
                url: "https://*.service-now.com/*".to_string(),
                tab_id: None,
                no_auto_run: false,
                timeout_secs: 1,
            },
        }));
        assert_denied(Commands::Snu(SnuArgs {
            command: SnuCommands::Tab(SnuTabArgs {
                command: SnuTabCommands::Activate {
                    url: "https://dev.service-now.com/".to_string(),
                    reload: true,
                    wait_for_load: false,
                    open_if_not_found: true,
                    timeout_secs: 1,
                },
            }),
        }));
        assert_allowed(Commands::Snu(SnuArgs {
            command: SnuCommands::Broker(SnuBrokerArgs {
                command: SnuBrokerCommands::Status,
            }),
        }));
        assert_denied(Commands::Snu(SnuArgs {
            command: SnuCommands::Broker(SnuBrokerArgs {
                command: SnuBrokerCommands::Stop,
            }),
        }));
        assert_denied(Commands::Snu(SnuArgs {
            command: SnuCommands::Broker(SnuBrokerArgs {
                command: SnuBrokerCommands::Clear { instance: None },
            }),
        }));
        assert_allowed(Commands::Snu(SnuArgs {
            command: SnuCommands::Broker(SnuBrokerArgs {
                command: SnuBrokerCommands::Serve,
            }),
        }));
    }

    #[test]
    fn read_only_allows_local_management_but_denies_credential_export() {
        // Profile writes are local-only and now permitted in read-only mode.
        assert_allowed(Commands::Profile(ConfigArgs {
            command: ConfigCommands::Add(ProfileUpsertArgs {
                name: "dev".to_string(),
                instance: Some("https://dev.service-now.com".to_string()),
                auth_method: Some(CliAuthMethod::Basic),
                username: Some("admin".to_string()),
                client_id: None,
                oauth_grant_type: None,
                oauth_scope: None,
                oauth_redirect_host: None,
                oauth_redirect_port: None,
                oauth_redirect_path: None,
                cert_path: None,
                key_path: None,
                sso_login_url: None,
            }),
        }));
        assert_allowed(Commands::Profile(ConfigArgs {
            command: ConfigCommands::UseProfile(ProfileUseArgs {
                name: "dev".to_string(),
            }),
        }));
        assert_allowed(Commands::Profile(ConfigArgs {
            command: ConfigCommands::Sdk(ProfileSdkArgs {
                command: ProfileSdkCommands::Import(ProfileSdkImportArgs {
                    alias: None,
                    all: true,
                    set_default: false,
                }),
            }),
        }));
        // ...but exporting a stored credential into the on-disk now-sdk store is
        // a reusable-credential export and stays denied (same risk as `auth token`).
        assert_denied(Commands::Profile(ConfigArgs {
            command: ConfigCommands::Sdk(ProfileSdkArgs {
                command: ProfileSdkCommands::Export {
                    profile: "dev".to_string(),
                    alias: None,
                    set_default: false,
                },
            }),
        }));
        assert_denied(Commands::Profile(ConfigArgs {
            command: ConfigCommands::ExportNowSdk {
                profile: "dev".to_string(),
                alias: None,
                set_default: false,
            },
        }));
        assert_denied(Commands::Profile(ConfigArgs {
            command: ConfigCommands::Storage(ProfileStorageArgs {
                command: ProfileStorageCommands::Set {
                    mode: CliCredentialStoreMode::File,
                    keep_old_key: false,
                },
            }),
        }));
        assert_denied(Commands::Profile(ConfigArgs {
            command: ConfigCommands::Storage(ProfileStorageArgs {
                command: ProfileStorageCommands::Migrate {
                    overwrite: false,
                    delete_legacy: false,
                },
            }),
        }));
        // auth login/logout are local credential writes and now permitted.
        assert_allowed(Commands::Auth(AuthArgs {
            command: AuthCommands::Login {
                base: AuthLoginBaseArgs {
                    password: Some("secret".to_string()),
                    ..Default::default()
                },
                also_now_sdk: false,
                now_sdk_alias: None,
                set_now_sdk_default: false,
            },
        }));
        assert_allowed(Commands::Auth(AuthArgs {
            command: AuthCommands::Logout,
        }));
        assert_eq!(
            policy().decision_for_command(&Commands::Auth(AuthArgs {
                command: AuthCommands::Login {
                    base: AuthLoginBaseArgs {
                        password: Some("secret".to_string()),
                        ..Default::default()
                    },
                    also_now_sdk: true,
                    now_sdk_alias: Some("dev".to_string()),
                    set_now_sdk_default: false,
                },
            })),
            PolicyDecision::Deny {
                command: "auth login --also-now-sdk",
                capability: CommandCapability::CredentialExport,
                reason: "read-only policy does not allow exporting reusable credentials to the now-sdk store",
            }
        );
    }

    #[test]
    fn read_only_allows_domain_counts_but_denies_script_counts() {
        use crate::cli::args::DomainCountScope;
        let table = |counts| {
            Commands::Domain(crate::cli::args::DomainArgs {
                command: crate::cli::args::DomainCommands::Table {
                    table: "incident".parse().unwrap(),
                    counts,
                },
            })
        };
        assert_allowed(table(None));
        assert_allowed(table(Some(DomainCountScope::Visible)));
        assert_denied(table(Some(DomainCountScope::All)));
    }

    #[test]
    fn read_only_denies_mutating_and_sensitive_commands() {
        assert_denied(Commands::Auth(AuthArgs {
            command: AuthCommands::Token { reveal: false },
        }));
        assert_denied(Commands::Table(TableArgs {
            command: TableCommands::Update {
                table: "incident".parse().unwrap(),
                sys_id: "6816f79cc0a8016401c5a33be04be441".parse().unwrap(),
                data: Some("{}".to_string()),
            },
        }));
        assert_denied(Commands::Table(TableArgs {
            command: TableCommands::Delete {
                table: "incident".parse().unwrap(),
                sys_id: "6816f79cc0a8016401c5a33be04be441".parse().unwrap(),
                yes: true,
                ignore_not_found: true,
            },
        }));
        assert_denied(Commands::Api(ApiArgs {
            command: ApiCommands::Post {
                path: "/api/x/do".to_string(),
                data: Some("{}".to_string()),
                header: vec![],
            },
        }));
        assert_denied(Commands::Script(ScriptArgs {
            command: ScriptCommands::Run {
                file: None,
                code: Some("gs.info('x')".to_string()),
                scope: "global".to_string(),
                endpoint: "/sys.scripts.do".to_string(),
                rollback: false,
                sandbox: false,
                scriptlet: false,
                quota_managed_transaction: false,
            },
        }));
    }

    #[test]
    fn graphql_policy_allows_full_access_and_denies_read_only() {
        let command = Commands::Graphql(GraphqlArgs {
            document: Some("{ incident { number } }".to_string()),
            query: None,
            query_file: None,
            variables: None,
        });

        assert_eq!(
            ExecutionPolicy::full_access().decision_for_command(&command),
            PolicyDecision::Allow
        );
        assert_eq!(
            policy().decision_for_command(&command),
            PolicyDecision::Deny {
                command: "graphql",
                capability: CommandCapability::RemoteWrite,
                reason: "read-only policy does not allow GraphQL because documents may contain mutations and the endpoint requires POST",
            }
        );
    }

    #[test]
    fn read_only_allows_api_poll() {
        let command = Commands::Api(ApiArgs {
            command: ApiCommands::Poll(crate::cli::args::ApiPollArgs {
                path: "/api/sn_cicd/progress/123".to_string(),
                until: None,
                fail_on: None,
                preset: Some(crate::cli::args::ApiPollPreset::Cicd),
                interval_secs: 5,
                max_wait_secs: 600,
                progress_field: None,
                header: vec![],
            }),
        });
        assert_eq!(
            policy().decision_for_command(&command),
            PolicyDecision::Allow
        );
    }

    #[test]
    fn read_only_request_policy_allows_get_only() {
        assert!(
            policy()
                .ensure_request_allowed(&Method::GET, "/api/now/table/incident")
                .is_ok()
        );
        assert!(
            policy()
                .ensure_request_allowed(&Method::POST, "/api/now/table/incident")
                .is_err()
        );
    }
}
