use crate::models::validation::ValidationError;
use std::io::{IsTerminal, Read};
use std::path::Path;

pub const DEFAULT_MAX_STDIN_BYTES: u64 = 10 * 1024 * 1024;
/// Maximum payload size accepted via `--data @<file>` (10 MiB, matching stdin).
pub const DEFAULT_MAX_DATA_FILE_BYTES: u64 = DEFAULT_MAX_STDIN_BYTES;

pub fn read_to_string_limited<R: std::io::Read>(
    reader: R,
    max_bytes: u64,
    label: &str,
) -> anyhow::Result<String> {
    let mut limited = reader.take(max_bytes.saturating_add(1));
    let mut buf = String::new();
    limited.read_to_string(&mut buf)?;
    if buf.len() as u64 > max_bytes {
        return Err(ValidationError::new(format!(
            "{} exceeds the maximum supported size of {} bytes. Use a file-based workflow or reduce the input size.",
            label,
            max_bytes
        )).into());
    }
    Ok(buf)
}

/// Turn a file name chosen by a remote party into a safe name in the current
/// directory, or `None` if nothing usable is left.
///
/// Keeps only the last path component, and replaces control characters, path
/// and drive separators, and a leading dot, so the name can neither leave the
/// directory nor become a hidden configuration file such as `.envrc`.
pub fn safe_default_file_name(file_name: &str) -> Option<String> {
    // Split by hand: `Path` treats `\\` and `C:` as separators only on Windows,
    // which would give the same record a different name on each platform.
    let base_name = file_name
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()?
        .trim();
    if matches!(base_name, "" | "." | "..") {
        return None;
    }
    let mut sanitized: String = base_name
        .chars()
        .map(|ch| {
            if ch.is_control() || ch == ':' {
                '_'
            } else {
                ch
            }
        })
        .collect();
    if sanitized.starts_with('.') {
        sanitized.replace_range(..1, "_");
    }
    Some(sanitized)
}

/// Create a file whose name the user did not choose, refusing to replace an
/// existing file or follow a symlink.
pub fn create_new_output_file(path: &Path) -> anyhow::Result<std::fs::File> {
    std::fs::File::create_new(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            ValidationError::new(format!(
                "'{}' already exists and was not overwritten. Pass --out <path> to choose the output file.",
                path.display()
            ))
            .into()
        } else {
            anyhow::anyhow!("Failed to create output file '{}': {error}", path.display())
        }
    })
}

/// Remove leading byte-order marks from piped text.
///
/// Windows PowerShell 5.1 prefixes piped native-command input with U+FEFF
/// when `$OutputEncoding` emits a BOM. The mark is invisible, so a piped
/// secret would otherwise be stored with it and fail authentication.
pub fn strip_byte_order_marks(text: &str) -> &str {
    text.trim_start_matches('\u{feff}')
}

/// Reads a user-supplied input file, reporting failures as
/// [`InputFileError`](crate::error::InputFileError) so the error names the
/// argument (for example `--file`) without echoing the private path.
pub fn read_input_file(
    path: &Path,
    label: &'static str,
    argument: &'static str,
) -> anyhow::Result<Vec<u8>> {
    std::fs::read(path).map_err(|error| {
        crate::error::InputFileError {
            label,
            argument,
            kind: error.kind(),
        }
        .into()
    })
}

/// [`read_input_file`] for UTF-8 text inputs.
pub fn read_input_file_to_string(
    path: &Path,
    label: &'static str,
    argument: &'static str,
) -> anyhow::Result<String> {
    let bytes = read_input_file(path, label, argument)?;
    String::from_utf8(bytes).map_err(|_| {
        ValidationError::new(format!("{label} passed to {argument} is not valid UTF-8")).into()
    })
}

/// [`read_input_file_to_string`] bounded to `max_bytes` so oversized `--data @<file>`
/// inputs fail with a validation error instead of exhausting memory.
pub fn read_input_file_to_string_limited(
    path: &Path,
    max_bytes: u64,
    label: &'static str,
    argument: &'static str,
) -> anyhow::Result<String> {
    let map_io = |error: std::io::Error| -> anyhow::Error {
        crate::error::InputFileError {
            label,
            argument,
            kind: error.kind(),
        }
        .into()
    };
    let file = std::fs::File::open(path).map_err(map_io)?;
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(map_io)?;
    if bytes.len() as u64 > max_bytes {
        return Err(ValidationError::new(format!(
            "{label} passed to {argument} exceeds the maximum supported size of {max_bytes} bytes."
        ))
        .into());
    }
    String::from_utf8(bytes).map_err(|_| {
        ValidationError::new(format!("{label} passed to {argument} is not valid UTF-8")).into()
    })
}

/// Resolve a `--data` value supporting inline text, `@<path>` file reads,
/// `@@<literal>` escaping for raw payloads starting with `@`, and `-` for stdin.
pub fn read_explicit_data_arg(raw: &str, label: &'static str) -> anyhow::Result<String> {
    let stdin = std::io::stdin();
    read_explicit_data_arg_from(raw, stdin.lock(), label)
}

/// Testable core of [`read_explicit_data_arg`].
pub fn read_explicit_data_arg_from<R: Read>(
    raw: &str,
    reader: R,
    label: &'static str,
) -> anyhow::Result<String> {
    if raw == "-" {
        let buf = read_to_string_limited(reader, DEFAULT_MAX_STDIN_BYTES, label)?;
        if buf.trim().is_empty() {
            return Err(ValidationError::new(
                "No data received from stdin for --data -. Pipe a non-empty payload on stdin.",
            )
            .into());
        }
        return Ok(buf);
    }

    if let Some(rest) = raw.strip_prefix('@') {
        if rest.starts_with('@') {
            return Ok(rest.to_string());
        }
        if rest.trim().is_empty() {
            return Err(ValidationError::new(
                "Invalid --data file reference: provide a file path after '@', or use '@@' for a literal '@'.",
            )
            .into());
        }
        return read_input_file_to_string_limited(
            Path::new(rest),
            DEFAULT_MAX_DATA_FILE_BYTES,
            label,
            "--data",
        );
    }

    Ok(raw.to_string())
}

/// Resolve a required `--data` argument (inline, `@<path>`, or `-`) or fall
/// back to non-TTY stdin when `--data` is omitted.
pub fn read_data_arg(
    data: Option<String>,
    label: &'static str,
    command_hint: &str,
) -> anyhow::Result<String> {
    let stdin = std::io::stdin();
    read_data_arg_from(data, stdin.lock(), stdin.is_terminal(), label, command_hint)
}

/// Testable core of [`read_data_arg`].
pub fn read_data_arg_from<R: Read>(
    data: Option<String>,
    reader: R,
    is_tty: bool,
    label: &'static str,
    command_hint: &str,
) -> anyhow::Result<String> {
    if let Some(raw) = data {
        return read_explicit_data_arg_from(&raw, reader, label);
    }

    if is_tty {
        return Err(ValidationError::new(format!(
            "No data provided. Use --data '<json>', --data @<file>, --data -, or pipe input to snow-cli {command_hint}."
        ))
        .into());
    }

    let buf = read_to_string_limited(reader, DEFAULT_MAX_STDIN_BYTES, label)?;
    if buf.trim().is_empty() {
        return Err(ValidationError::new(format!(
            "No data received from stdin. Pipe a non-empty payload to snow-cli {command_hint}."
        ))
        .into());
    }

    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_to_string_limited_rejects_oversized_input() {
        let err = read_to_string_limited(std::io::Cursor::new(b"abcdef"), 5, "stdin")
            .unwrap_err()
            .to_string();
        assert!(err.contains("exceeds"));
        assert_eq!(
            read_to_string_limited(std::io::Cursor::new(b"abc"), 5, "stdin").unwrap(),
            "abc"
        );
    }

    #[test]
    fn safe_default_file_name_stays_visible_and_in_the_directory() {
        for (input, expected) in [
            ("../../secret.txt", Some("secret.txt")),
            ("nested/report.pdf", Some("report.pdf")),
            ("/etc/passwd", Some("passwd")),
            ("C:evil.exe", Some("C_evil.exe")),
            (r"..\..\secret.txt", Some("secret.txt")),
            (r"C:\temp\report.pdf", Some("report.pdf")),
            (".envrc", Some("_envrc")),
            ("..", None),
            (r"nested\..", None),
            ("", None),
        ] {
            assert_eq!(
                safe_default_file_name(input).as_deref(),
                expected,
                "{input:?}"
            );
        }
    }

    #[test]
    fn strip_byte_order_marks_removes_only_leading_marks() {
        assert_eq!(strip_byte_order_marks("\u{feff}abc"), "abc");
        assert_eq!(strip_byte_order_marks("\u{feff}\u{feff}abc"), "abc");
        assert_eq!(strip_byte_order_marks("a\u{feff}bc"), "a\u{feff}bc");
        assert_eq!(strip_byte_order_marks("abc"), "abc");
    }

    #[test]
    fn read_input_file_names_argument_not_path() {
        let path = std::path::Path::new("definitely-missing-snow-cli-input.json");
        let error = read_input_file(path, "Dataset file", "--file").unwrap_err();
        let typed = error
            .downcast_ref::<crate::error::InputFileError>()
            .expect("typed input file error");
        assert_eq!(typed.kind, std::io::ErrorKind::NotFound);
        let message = error.to_string();
        assert!(message.contains("--file"));
        assert!(
            !message.contains("definitely-missing"),
            "path must not leak"
        );
    }

    #[test]
    fn read_data_arg_supports_at_file_dash_stdin_and_escape() {
        let dir = tempfile::tempdir().unwrap();
        let payload_path = dir.path().join("payload.json");
        std::fs::write(&payload_path, r#"{"plugin":"hr"}"#).unwrap();

        let from_file = read_data_arg_from(
            Some(format!("@{}", payload_path.display())),
            std::io::Cursor::new(b""),
            true,
            "API request body",
            "api post <path>",
        )
        .unwrap();
        assert_eq!(from_file, r#"{"plugin":"hr"}"#);

        let from_dash = read_data_arg_from(
            Some("-".to_string()),
            std::io::Cursor::new(br#"{"from":"dash"}"#),
            true,
            "API request body",
            "api post <path>",
        )
        .unwrap();
        assert_eq!(from_dash, r#"{"from":"dash"}"#);

        let escaped = read_data_arg_from(
            Some("@@literal".to_string()),
            std::io::Cursor::new(b""),
            true,
            "API request body",
            "api post <path>",
        )
        .unwrap();
        assert_eq!(escaped, "@literal");
    }

    #[test]
    fn read_data_arg_errors_safely_on_bad_at_file_and_empty_dash() {
        let missing = read_explicit_data_arg_from(
            "@/tmp/definitely-missing-snow-cli-secret-dir/body.json",
            std::io::Cursor::new(b""),
            "API request body",
        )
        .unwrap_err();
        let typed = missing
            .downcast_ref::<crate::error::InputFileError>()
            .expect("missing @file should return InputFileError");
        assert_eq!(typed.argument, "--data");
        assert!(
            !missing.to_string().contains("definitely-missing"),
            "path must not leak"
        );

        let empty_ref =
            read_explicit_data_arg_from("@", std::io::Cursor::new(b""), "API request body")
                .unwrap_err();
        assert!(empty_ref.downcast_ref::<ValidationError>().is_some());

        let empty_dash =
            read_explicit_data_arg_from("-", std::io::Cursor::new(b"   \n"), "API request body")
                .unwrap_err();
        assert!(empty_dash.downcast_ref::<ValidationError>().is_some());

        let dir = tempfile::tempdir().unwrap();
        let big_path = dir.path().join("big.json");
        std::fs::write(&big_path, b"abcdef").unwrap();
        let oversized =
            read_input_file_to_string_limited(&big_path, 5, "API request body", "--data")
                .unwrap_err();
        assert!(oversized.downcast_ref::<ValidationError>().is_some());
    }
}
