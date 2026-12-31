//! Pure Agent filesystem request admission, custody and response projections.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_file_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileRoute {
    Upload,
    Transfer,
    Operation,
}

/// Select the dedicated upload budget, a full transfer or the operation budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_route_rule(path, method, result)))]
pub fn file_route(path: Option<&str>, method: &str) -> FileRoute {
    match path {
        None => FileRoute::Transfer,
        Some(path) => {
            if path == "/api/v1/agents/{id}/files" && method == "POST" {
                FileRoute::Upload
            } else if path == "/api/v1/agents/{id}/files/content"
                || path == "/api/v1/agents/{id}/files/download"
            {
                FileRoute::Transfer
            } else {
                FileRoute::Operation
            }
        }
    }
}

/// The body-size hint is used only when representable and strictly below the bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_upload_length_rule(hint, limit, result)))]
pub fn file_upload_length(hint: Option<u64>, limit: usize) -> Option<usize> {
    match hint {
        Some(length) if length < limit as u64 => Some(length as usize),
        _ => None,
    }
}

/// An admitted preview has a nonempty path and a requested size of 1–1 MiB.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_preview_rule(path, max_bytes, result)))]
pub fn file_preview(path: &str, max_bytes: Option<u64>) -> bool {
    !path.is_empty() && matches!(max_bytes, Some(1..=1048576))
}

/// Only prepared GET/HEAD content previews already hold the outer capacity permit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_prepared_preview_rule(path, method, query, result)))]
pub fn file_prepared_preview(
    path: Option<&str>,
    method: &str,
    query: Option<(&str, Option<u64>)>,
) -> bool {
    if method != "GET" && method != "HEAD" {
        return false;
    }
    match path {
        Some(path) if path == "/api/v1/agents/{id}/files/content" => match query {
            Some((path, max_bytes)) => file_preview(path, max_bytes),
            None => false,
        },
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FileTransfer {
    AlreadyPrepared,
    Acquire(Option<usize>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_transfer_rule(prepared, length, result)))]
pub fn file_transfer(prepared: bool, length: Option<usize>) -> FileTransfer {
    if prepared {
        FileTransfer::AlreadyPrepared
    } else {
        FileTransfer::Acquire(length)
    }
}

/// Preserve the acquired permit or report unavailable capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_permit_rule(permit, result)))]
pub fn file_permit_result<P>(permit: Option<P>) -> Result<Option<P>, ()> {
    match permit {
        Some(permit) => Ok(Some(permit)),
        None => Err(()),
    }
}

/// Preserve an observed success; convert an observed refusal to the supplied route refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_observation_rule(observed, refusal, result)))]
pub fn file_observation<T, E, R>(observed: Result<T, E>, refusal: R) -> Result<T, R> {
    match observed {
        Ok(value) => Ok(value),
        Err(_) => Err(refusal),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FileQueryPlan<T> {
    Prepared(T),
    DecodeUri,
}

/// A prepared query wins without consulting the URI decoder.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_query_plan_rule(prepared, result)))]
pub fn file_query_plan<T>(prepared: Option<T>) -> FileQueryPlan<T> {
    match prepared {
        Some(value) => FileQueryPlan::Prepared(value),
        None => FileQueryPlan::DecodeUri,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileInputError {
    TooLarge,
    Invalid,
}

/// Preserve the write decoder's oversized classification and accepted body.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_write_input_rule(observed, result)))]
pub fn file_write_input<T>(observed: Result<T, u16>) -> Result<T, FileInputError> {
    // RFC 9110 §15.5.14 defines the HTTP 413 response.
    match observed {
        Ok(value) => Ok(value),
        Err(413) => Err(FileInputError::TooLarge),
        Err(_) => Err(FileInputError::Invalid),
    }
}

/// Keep the complete observed resource context and its own optional credential together.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_resource_rule(observed, result)))]
pub fn file_resource<C, K>(observed: Option<(C, Option<K>)>) -> (Option<C>, Option<K>) {
    match observed {
        Some((context, credential)) => (Some(context), credential),
        None => (None, None),
    }
}

/// The filename is the exact byte suffix after the last slash, including an empty suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_basename_rule(path@, result)))]
pub fn file_basename_start(path: &[u8]) -> usize {
    let mut index = 0;
    let mut start = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= index <= path.len(),
            start > 0 ==> path@[start as int - 1] == b'/',
            forall|i: int| start <= i < index ==> #[trigger] path@[i] != b'/',
        decreases path.len() - index
    ))]
    while index < path.len() {
        if path[index] == b'/' {
            start = index + 1;
        }
        index += 1;
    }
    start
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DownloadByte {
    Literal(u8),
    Escaped(u8, u8),
}

/// Encode one byte for the filename* field using the established safe alphabet and uppercase hex.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_download_byte_rule(byte, result)))]
pub fn file_download_byte(byte: u8) -> DownloadByte {
    if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.') {
        DownloadByte::Literal(byte)
    } else {
        let high = byte / 16;
        let low = byte % 16;
        let high = if high < 10 {
            b'0' + high
        } else {
            b'A' + high - 10
        };
        let low = if low < 10 {
            b'0' + low
        } else {
            b'A' + low - 10
        };
        DownloadByte::Escaped(high, low)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FileFailure<A, C> {
    Access(A),
    Capacity(C),
    NotFound,
    TooLarge,
    Invalid,
    NameTooLong,
    NotReady,
    Conflict,
    RenameDisabled,
    NameTaken,
    RenamePermission,
    Unsupported,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FileReply<A, C> {
    Access(A),
    Capacity(C),
    Problem(u16, &'static str, &'static str),
}

/// Keep delegated access/capacity failures and the exact public metadata of every file refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_failure_rule(reason, result)))]
pub fn file_failure<A, C>(reason: FileFailure<A, C>) -> FileReply<A, C> {
    // HTTP status codes are defined by RFC 9110 §15.
    use FileFailure::*;
    match reason {
        Access(error) => FileReply::Access(error),
        Capacity(error) => FileReply::Capacity(error),
        NotFound => FileReply::Problem(404, "file_not_found", "File or directory does not exist."),
        TooLarge => FileReply::Problem(413, "file_too_large", "File exceeds the selected size limit."),
        Invalid => FileReply::Problem(400, "invalid_file_request", "File path or content is invalid."),
        NameTooLong => FileReply::Problem(400, "file_name_too_long", "File and folder names must be at most 255 UTF-8 bytes."),
        NotReady => FileReply::Problem(409, "file_runtime_not_ready", "The Agent runtime is not ready."),
        Conflict => FileReply::Problem(409, "file_conflict", "The file changed; refresh before saving."),
        RenameDisabled => FileReply::Problem(409, "file_rename_disabled", "File rename is not enabled."),
        NameTaken => FileReply::Problem(409, "file_name_taken", "A file or folder already has that name. Choose a different name."),
        RenamePermission => FileReply::Problem(403, "file_rename_permission", "This folder does not allow renaming. Choose a writable folder or ask the owner to check its permissions."),
        Unsupported => FileReply::Problem(409, "file_runtime_unsupported", "This runtime does not expose its persistent home."),
        Unavailable => FileReply::Problem(503, "file_unavailable", "Filesystem access is temporarily unavailable."),
    }
}
