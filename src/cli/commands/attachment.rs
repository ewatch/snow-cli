use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use crate::cli::args::{AttachmentArgs, AttachmentCommands, OutputFormat};
use crate::cli::output;
use crate::client::pagination::PaginationConfig;
use crate::models::identifiers::EncodedQueryValue;

const MAX_ATTACHMENT_UPLOAD_BYTES: u64 = 100 * 1024 * 1024;

/// Bounded default row count for `attachment list` without `--limit`/`--all`,
/// matching `table list`.
const DEFAULT_ATTACHMENT_LIST_LIMIT: usize = 20;

/// Metadata fields `attachment list` returns. The Attachment API returns about
/// 20 columns per attachment and ignores `sysparm_fields`.
const ATTACHMENT_LIST_FIELDS: [&str; 7] = [
    "sys_id",
    "file_name",
    "content_type",
    "size_bytes",
    "table_name",
    "table_sys_id",
    "download_link",
];

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone)]
struct AttachmentRecord {
    #[serde(default)]
    sys_id: String,
    #[serde(default)]
    file_name: String,
    #[serde(default)]
    content_type: String,
    #[serde(default)]
    size_bytes: String,
    #[serde(default)]
    table_name: String,
    #[serde(default)]
    table_sys_id: String,
    #[serde(default)]
    download_link: String,
}

#[derive(Debug, serde::Deserialize)]
struct AttachmentSingleResponse {
    result: AttachmentRecord,
}

pub async fn handle(
    args: AttachmentArgs,
    profile: &str,
    format: &OutputFormat,
    instance: Option<&str>,
    timeout_secs: Option<u64>,
) -> anyhow::Result<()> {
    match args.command {
        AttachmentCommands::List(crate::cli::args::AttachmentListArgs {
            table,
            sys_id,
            limit,
            offset,
            all,
        }) => {
            tracing::info!(table = %table, sys_id = %sys_id, "Listing attachments");
            // sys_id is also embedded in an encoded query below, so it must
            // additionally satisfy the (stricter, operator-character-free)
            // encoded-query rules on top of the path-segment rules already
            // enforced by the `SysId` clap type.
            let _: EncodedQueryValue = sys_id.as_str().parse()?;

            let mut client =
                crate::client::build_client_with_timeout(profile, instance, timeout_secs)?;
            let query = format!("table_name={table}^table_sys_id={sys_id}");
            let pagination = PaginationConfig::default()
                .with_limit((!all).then(|| limit.unwrap_or(DEFAULT_ATTACHMENT_LIST_LIMIT)))
                .with_offset(offset);
            // The Attachment API ignores `sysparm_fields`, so project the
            // documented metadata fields client-side.
            let mut result = client
                .get_paged_records(
                    "/api/now/attachment",
                    &[("sysparm_query", query.as_str())],
                    &pagination,
                )
                .await?;
            for record in &mut result.records {
                record
                    .fields
                    .retain(|field, _| ATTACHMENT_LIST_FIELDS.contains(&field.as_str()));
            }

            output::print_table_list(&result, format)?;
            Ok(())
        }
        AttachmentCommands::Download(crate::cli::args::AttachmentDownloadArgs {
            sys_id,
            out_path,
        }) => {
            tracing::info!("Downloading attachment: {}", sys_id);

            let mut client =
                crate::client::build_client_with_timeout(profile, instance, timeout_secs)?;
            let meta_path = format!("/api/now/attachment/{sys_id}");
            let metadata: AttachmentSingleResponse = client.get_json(&meta_path).await?;

            let destination = DownloadTarget::new(&metadata.result, out_path);
            let download_path = if metadata.result.download_link.is_empty() {
                format!("/api/now/attachment/{sys_id}/file")
            } else {
                metadata.result.download_link.clone()
            };

            download_attachment_file(&mut client, &download_path, &destination).await?;

            output::print_status(
                &format!(
                    "Downloaded attachment {} to {}",
                    metadata.result.file_name,
                    destination.path().display()
                ),
                format,
            )?;
            Ok(())
        }
        AttachmentCommands::Upload {
            table,
            sys_id,
            file,
        } => {
            tracing::info!("Uploading {} to {}/{}", file, table, sys_id);

            let path = PathBuf::from(&file);
            let file_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| {
                    anyhow::anyhow!("Unable to determine filename from path '{}'.", file)
                })?
                .to_string();

            let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            if bytes > MAX_ATTACHMENT_UPLOAD_BYTES {
                anyhow::bail!(
                    "Attachment '{}' is {} bytes, exceeding the maximum upload size of {} bytes.",
                    file,
                    bytes,
                    MAX_ATTACHMENT_UPLOAD_BYTES
                );
            }

            if std::io::stderr().is_terminal() {
                eprintln!("Uploading '{}' ({} bytes)...", file_name, bytes);
            }

            let file_bytes = crate::cli::io::read_input_file(&path, "Attachment file", "--file")?;

            let mut client =
                crate::client::build_client_with_timeout(profile, instance, timeout_secs)?;
            let response = client
                .upload_attachment(table.as_str(), sys_id.as_str(), &file_name, file_bytes)
                .await?;

            let status = response.status();
            let body = response.text().await?;
            if !(200..300).contains(&status) {
                return Err(crate::client::error::ApiError::from_status(
                    status,
                    client.base_url(),
                    Some(body),
                )
                .into());
            }

            let created: AttachmentSingleResponse = serde_json::from_str(&body)
                .map_err(|e| anyhow::anyhow!("Failed to parse upload response JSON: {e}"))?;

            output::print_output(&created.result, format)?;
            Ok(())
        }
    }
}

/// Where a download is written, and whether it may replace an existing file.
enum DownloadTarget {
    /// `--out`: the user chose the path, so an existing file is replaced.
    Chosen(PathBuf),
    /// Named by the attachment, which anyone who can attach files controls.
    Default(PathBuf),
}

impl DownloadTarget {
    fn new(record: &AttachmentRecord, output: Option<String>) -> Self {
        match output {
            Some(path) => Self::Chosen(PathBuf::from(path)),
            None => Self::Default(PathBuf::from(
                crate::cli::io::safe_default_file_name(&record.file_name)
                    .unwrap_or_else(|| format!("{}.bin", record.sys_id)),
            )),
        }
    }

    fn path(&self) -> &Path {
        match self {
            Self::Chosen(path) | Self::Default(path) => path,
        }
    }

    fn create(&self) -> anyhow::Result<std::fs::File> {
        match self {
            Self::Chosen(path) => std::fs::File::create(path).map_err(|error| {
                anyhow::anyhow!("Failed to create output file '{}': {error}", path.display())
            }),
            Self::Default(path) => crate::cli::io::create_new_output_file(path),
        }
    }
}

async fn download_attachment_file(
    client: &mut crate::client::SnowClient,
    path: &str,
    destination: &DownloadTarget,
) -> anyhow::Result<()> {
    let mut response = client.download_attachment(path).await?;

    let status = response.status();
    if !(200..300).contains(&status) {
        let body = response.text().await.unwrap_or_default();
        return Err(crate::client::error::ApiError::from_status(
            status,
            client.base_url(),
            Some(body),
        )
        .into());
    }

    let mut file = tokio::fs::File::from_std(destination.create()?);
    let result = write_attachment_body(&mut response, &mut file).await;
    if result.is_err() && matches!(destination, DownloadTarget::Default(_)) {
        // This call created the file; a leftover partial one would block a retry.
        drop(file);
        let _ = std::fs::remove_file(destination.path());
    }
    result
}

async fn write_attachment_body(
    response: &mut crate::client::ClientResponse,
    file: &mut tokio::fs::File,
) -> anyhow::Result<()> {
    use tokio::io::AsyncWriteExt;

    let total = response.content_length();
    let mut downloaded: u64 = 0;
    let show_progress = std::io::stderr().is_terminal() && total.unwrap_or(0) >= 1_048_576;

    while let Some(chunk) = response.next_chunk().await? {
        file.write_all(&chunk).await?;
        downloaded += chunk.len() as u64;

        if show_progress {
            if let Some(size) = total {
                let pct = (downloaded as f64 / size as f64) * 100.0;
                eprint!("\rDownloading... {:>5.1}% ({}/{})", pct, downloaded, size);
            } else {
                eprint!("\rDownloading... {} bytes", downloaded);
            }
        }
    }

    file.flush().await?;

    if show_progress {
        eprintln!();
    }

    Ok(())
}
