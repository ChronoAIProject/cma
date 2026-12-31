use cma_runtime_wire::wire::{RequestFrame, WireFailure, WireOperation};

#[test]
fn typed_operation_tags_keep_the_native_serde_spelling() {
    use WireOperation::*;

    for (operation, name) in [
        (BrowserControl, "browser_control"),
        (Browser, "browser"),
        (UploadAgentAttachment, "upload_agent_attachment"),
        (ListAgentFiles, "list_agent_files"),
        (ReadAgentFile, "read_agent_file"),
        (WriteAgentFile, "write_agent_file"),
        (DeleteAgentFile, "delete_agent_file"),
        (RenameAgentFile, "rename_agent_file"),
        (CacheSkillArchive, "cache_skill_archive"),
        (RuntimeStatus, "runtime_status"),
        (PreparedAgentStatus, "prepared_agent_status"),
        (ToolProxyStatus, "tool_proxy_status"),
        (Resources, "resources"),
    ] {
        let failure = WireFailure {
            operation,
            code: String::new(),
            detail: "detail".into(),
            retryable: false,
        };
        let expected = serde_json::json!({
            "operation": name, "code": "", "detail": "detail", "retryable": false,
        });
        assert_eq!(serde_json::to_value(&failure).unwrap(), expected);
        assert_eq!(serde_json::from_value::<WireFailure>(expected).unwrap(), failure);
    }
    assert_eq!(RequestFrame::Resources.operation(), Resources);
    assert!(serde_json::from_str::<WireOperation>(r#""BrowserControl""#).is_err());
    assert!(serde_json::from_str::<WireOperation>(r#""browser-control""#).is_err());
}
