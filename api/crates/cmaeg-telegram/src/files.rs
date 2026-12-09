//! Telegram file response interpretation and safe relative paths.
use serde_json::Value;

/// The longest file path Telegram is expected to name.
const MAX_FILE_PATH_BYTES: usize = 256;

/// Why a Telegram file could not be obtained.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileError {
    /// Telegram does not serve files this large to bots.
    TooLarge,
    NotFound,
    RateLimited,
    /// Refused locally before any request, such as an unsafe file path.
    Rejected,
    /// Any other failure, including transport errors.
    Unavailable,
}

/// `getFile`'s answer. Telegram omits the path for a file it will not serve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelegramFile {
    pub file_path: Option<String>,
    pub file_size: Option<u64>,
}

pub fn parse_file_response(status: u16, value: &Value) -> Result<TelegramFile, FileError> {
    match status {
        200 if value["ok"] == true => Ok(TelegramFile {
            file_path: value["result"]["file_path"].as_str().map(str::to_owned),
            file_size: value["result"]["file_size"].as_u64(),
        }),
        400 if too_big(value) => Err(FileError::TooLarge),
        400 | 404 => Err(FileError::NotFound),
        429 => Err(FileError::RateLimited),
        _ => Err(FileError::Unavailable),
    }
}

/// Telegram reports an oversized file as a 400 whose description says so.
fn too_big(value: &Value) -> bool {
    value["description"]
        .as_str()
        .is_some_and(|description| description.to_ascii_lowercase().contains("file is too big"))
}

/// `^[A-Za-z0-9_./-]{1,256}$` with no `..` segment and no leading `/`, so the
/// path cannot climb out of the token's file directory; percent signs, and so
/// encoded dots, are outside the alphabet.
pub fn valid_file_path(path: &str) -> bool {
    (1..=MAX_FILE_PATH_BYTES).contains(&path.len())
        && path
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'/' | b'-'))
        && !path.starts_with('/')
        && !path.split('/').any(|segment| segment == "..")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn file_paths_stay_inside_the_token_directory() {
        for path in [
            "photos/file_1.jpg",
            "documents/report-v2.pdf",
            "voice/a.b.c.oga",
            "x",
        ] {
            assert!(valid_file_path(path), "{path}");
        }
        for path in [
            "",
            "/etc/passwd",
            "../x",
            "photos/../../x",
            "photos/..",
            "%2e%2e/x",
            "photos/a b.jpg",
            "photos/a?b",
            "photos\\a",
            &"a".repeat(257),
        ] {
            assert!(!valid_file_path(path), "{path}");
        }
    }

    #[test]
    fn only_a_too_big_description_is_too_large() {
        assert!(too_big(
            &json!({"description": "Bad Request: file is too big"})
        ));
        assert!(too_big(
            &json!({"description": "Bad Request: FILE IS TOO BIG"})
        ));
        assert!(!too_big(
            &json!({"description": "Bad Request: wrong file_id"})
        ));
        assert!(!too_big(&json!({})));
    }
}
