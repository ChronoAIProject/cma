use cma_api_rest::agent_file_rules::*;
use cma_api_rest::rest::AgentFileQuery;

#[test]
fn file_route_admission_preserves_capacity_boundaries() {
    let root = Some("/api/v1/agents/{id}/files");
    let content = Some("/api/v1/agents/{id}/files/content");
    let download = Some("/api/v1/agents/{id}/files/download");
    assert_eq!(file_route(root, "POST"), FileRoute::Upload);
    assert_eq!(file_route(root, "DELETE"), FileRoute::Operation);
    assert_eq!(file_route(root, "post"), FileRoute::Operation);
    assert_eq!(file_route(content, "GET"), FileRoute::Transfer);
    assert_eq!(file_route(download, "HEAD"), FileRoute::Transfer);
    assert_eq!(file_route(None, "GET"), FileRoute::Transfer);
    assert_eq!(file_upload_length(Some(8), 9), Some(8));
    assert_eq!(file_upload_length(Some(9), 9), None);
    assert_eq!(file_upload_length(None, 9), None);
    assert_eq!(file_upload_length(Some(u64::MAX), 9), None);

    let request = |body: serde_json::Value| {
        serde_json::from_value::<AgentFileQuery>(body).expect("valid file query")
    };
    assert!(request(serde_json::json!({"path":"folder/notes", "max_bytes":1048576})).is_preview());
    assert!(!request(serde_json::json!({"path":"folder/notes", "max_bytes":1048577})).is_preview());
    assert!(!request(serde_json::json!({"path":"", "max_bytes":1})).is_preview());
    assert!(!request(serde_json::json!({"path":"notes", "max_bytes":0})).is_preview());
    assert!(!request(serde_json::json!({"path":"notes"})).is_preview());
    let prepared = Some(("notes", Some(1)));
    assert!(file_prepared_preview(content, "HEAD", prepared));
    assert!(!file_prepared_preview(content, "POST", prepared));
    assert!(!file_prepared_preview(content, "GET", None));
    assert!(!file_prepared_preview(download, "GET", prepared));
    assert_eq!(file_transfer(true, Some(8)), FileTransfer::AlreadyPrepared);
    assert_eq!(
        file_transfer(false, Some(8)),
        FileTransfer::Acquire(Some(8))
    );
    assert_eq!(file_permit_result(Some(7)), Ok(Some(7)));
    assert_eq!(file_permit_result(None::<u32>), Err(()));
}

#[test]
fn file_input_and_refusals_preserve_original_outcomes() {
    let file = ("old/file", "new/file", Some("expected-content"), true);
    assert_eq!(file_observation(Ok::<_, ()>(file), "invalid"), Ok(file));
    assert_eq!(
        file_observation(Err::<(), _>(422), "invalid"),
        Err("invalid")
    );
    assert_eq!(file_query_plan(Some(file)), FileQueryPlan::Prepared(file));
    assert_eq!(file_query_plan(None::<u8>), FileQueryPlan::DecodeUri);
    assert_eq!(file_write_input(Ok(file)), Ok(file));
    assert_eq!(
        file_write_input(Err::<(), _>(413)),
        Err(FileInputError::TooLarge)
    );
    assert_eq!(
        file_write_input(Err::<(), _>(422)),
        Err(FileInputError::Invalid)
    );
    assert_eq!(
        file_resource(Some(("caller", Some("credential")))),
        (Some("caller"), Some("credential"))
    );
    assert_eq!(
        file_resource(Some(("caller", None::<&str>))),
        (Some("caller"), None)
    );
    assert_eq!(file_resource(None::<(&str, Option<&str>)>), (None, None));

    assert_eq!(
        file_failure::<_, u8>(FileFailure::Access("access-refusal")),
        FileReply::Access("access-refusal")
    );
    assert_eq!(
        file_failure::<u8, _>(FileFailure::Capacity("capacity-refusal")),
        FileReply::Capacity("capacity-refusal")
    );
    for (failure, status, code, detail) in [
        (FileFailure::NotFound, 404, "file_not_found", "File or directory does not exist."),
        (FileFailure::TooLarge, 413, "file_too_large", "File exceeds the selected size limit."),
        (FileFailure::Invalid, 400, "invalid_file_request", "File path or content is invalid."),
        (FileFailure::NameTooLong, 400, "file_name_too_long", "File and folder names must be at most 255 UTF-8 bytes."),
        (FileFailure::NotReady, 409, "file_runtime_not_ready", "The Agent runtime is not ready."),
        (FileFailure::Conflict, 409, "file_conflict", "The file changed; refresh before saving."),
        (FileFailure::RenameDisabled, 409, "file_rename_disabled", "File rename is not enabled."),
        (FileFailure::NameTaken, 409, "file_name_taken", "A file or folder already has that name. Choose a different name."),
        (FileFailure::RenamePermission, 403, "file_rename_permission", "This folder does not allow renaming. Choose a writable folder or ask the owner to check its permissions."),
        (FileFailure::Unsupported, 409, "file_runtime_unsupported", "This runtime does not expose its persistent home."),
        (FileFailure::Unavailable, 503, "file_unavailable", "Filesystem access is temporarily unavailable."),
    ] {
        assert_eq!(file_failure::<u8, u8>(failure), FileReply::Problem(status, code, detail));
    }
}

#[test]
fn file_download_encoding_preserves_exact_safe_filename() {
    assert_eq!(file_basename_start(b"a/b/c"), 4);
    assert_eq!(file_basename_start(b"no-slash"), 0);
    assert_eq!(file_basename_start(b"trailing/"), 9);
    assert_eq!(file_basename_start(b""), 0);
    for byte in u8::MIN..=u8::MAX {
        let expected = if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.') {
            DownloadByte::Literal(byte)
        } else {
            let hex = format!("{byte:02X}");
            DownloadByte::Escaped(hex.as_bytes()[0], hex.as_bytes()[1])
        };
        assert_eq!(file_download_byte(byte), expected, "byte {byte}");
    }
}
