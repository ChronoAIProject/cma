//! Shared control frames use an inline tag, unlike the fenced v4 mutations.
use super::assert_json;
use crate::wire::{AgentRef, RequestFrame, ResponseFrame, WireFailure, WireOperation};
use crate::*;

#[test]
fn runtime_status() {
    use crate::owner_protocol::{SandboxOwnerRecord, SandboxOwnerWatermark};
    use crate::wire::v4::*;

    assert_json(
        RequestFrame::RuntimeStatus(RuntimeStatusRequest {
            sandbox_id: "sandbox".into(),
            generation: 2,
            home_identity: "home".into(),
        }),
        r#"{"t":"runtime_status","sandbox_id":"sandbox","generation":2,"home_identity":"home"}"#,
    );
    let status = RuntimeStatus {
        agent_browser: true,
        agent_filesystem: true,
        agent_attachment_upload: true,
        agent_skill_install: true,
        agent_skill_upgrade: true,
        agent_model_catalog: true,
        exact_github_credential_route: true,
        github_repository_scope: true,
        sandbox_id: "sandbox".into(),
        generation: 2,
        home_identity: "home".into(),
        boot_id: "boot".into(),
        installation_ready: true,
        credential_ready: true,
        restore_pending: false,
        agent_processes: 1,
        owner_watermark: Some(SandboxOwnerWatermark {
            receiver: RuntimeIdentity {
                sandbox_id: "sandbox".into(),
                generation: 2,
                home_identity: "home".into(),
                boot_id: "boot".into(),
            },
            record: SandboxOwnerRecord::Absent,
        }),
    };
    assert_json(
        ResponseFrame::RuntimeStatus(status.clone()),
        concat!(
            r#"{"t":"runtime_status","agent_browser":true,"agent_filesystem":true,"agent_attachment_upload":true,"#,
            r#""agent_skill_install":true,"agent_skill_upgrade":true,"agent_model_catalog":true,"#,
            r#""exact_github_credential_route":true,"github_repository_scope":true,"sandbox_id":"sandbox","#,
            r#""generation":2,"home_identity":"home","boot_id":"boot","installation_ready":true,"credential_ready":true,"#,
            r#""restore_pending":false,"agent_processes":1,"owner_watermark":{"receiver":{"sandbox_id":"sandbox","#,
            r#""generation":2,"home_identity":"home","boot_id":"boot"},"record":{"state":"absent"}}}"#,
        ),
    );
    let minimal = RuntimeStatus {
        agent_browser: false,
        agent_filesystem: false,
        agent_attachment_upload: false,
        agent_skill_install: false,
        agent_skill_upgrade: false,
        agent_model_catalog: false,
        exact_github_credential_route: false,
        github_repository_scope: false,
        owner_watermark: None,
        agent_processes: 0,
        ..status
    };
    // The restore handler can also include status in a fenced response.
    assert_json(
        RestoreAndReopenBatchResponse::new(
            7,
            RestoreAndReopenBatchReceipt {
                rt_op_id: "op".into(),
                agents: vec![],
            },
        )
        .with_runtime_status(minimal.clone()),
        concat!(
            r#"{"authority_fence":7,"receipt":{"rt_op_id":"op","agents":[]},"runtime_status":{"sandbox_id":"sandbox","#,
            r#""generation":2,"home_identity":"home","boot_id":"boot","installation_ready":true,"credential_ready":true,"#,
            r#""restore_pending":false,"agent_processes":0}}"#,
        ),
    );
    assert_json(
        RuntimeStartupPolicyObservation {
            runtime: minimal.clone(),
            legacy_journal_recovery_enabled: false,
        },
        concat!(
            r#"{"runtime":{"sandbox_id":"sandbox","generation":2,"home_identity":"home","boot_id":"boot","#,
            r#""installation_ready":true,"credential_ready":true,"restore_pending":false,"agent_processes":0},"#,
            r#""legacy_journal_recovery_enabled":false}"#,
        ),
    );
    assert_json(
        RuntimeLedgerObservation::new(
            minimal,
            RuntimeLedgerStatus::Indexed {
                counters: RuntimeLedgerCounters {
                    store_id: "store".into(),
                    revision: 2,
                    receipt_scopes: 1,
                    operations: 4,
                    terminal: 1,
                    max_terminal_per_scope: 1,
                    admitted: 1,
                    started: 1,
                    indeterminate: 1,
                    authority: 2,
                    logical_processes: 0,
                    allocated_bytes: 128,
                    maximum_bytes: 256,
                },
            },
        ),
        concat!(
            r#"{"runtime_contract":"4","runtime":{"sandbox_id":"sandbox","generation":2,"home_identity":"home","#,
            r#""boot_id":"boot","installation_ready":true,"credential_ready":true,"restore_pending":false,"#,
            r#""agent_processes":0},"ledger":{"format":"indexed","counters":{"store_id":"store","revision":2,"#,
            r#""receipt_scopes":1,"operations":4,"terminal":1,"max_terminal_per_scope":1,"admitted":1,"started":1,"#,
            r#""indeterminate":1,"authority":2,"logical_processes":0,"allocated_bytes":128,"maximum_bytes":256}}}"#,
        ),
    );
}

#[test]
fn prepared_agent_status() {
    let request = PreparedAgentStatusRequest {
        sandbox_id: "sandbox".into(),
        generation: 2,
        home_identity: "home".into(),
        boot_id: "boot".into(),
        workspace_id: "ws".into(),
        slot: AgentSlot::new("agent-1"),
        open_rt_op_id: "op".into(),
        conversation_id: ConversationId::new("chat"),
        authority_fence: 7,
    };
    let literal = concat!(
        r#"{"t":"prepared_agent_status","sandbox_id":"sandbox","generation":2,"home_identity":"home","boot_id":"boot","#,
        r#""workspace_id":"ws","slot":"agent-1","open_rt_op_id":"op","conversation_id":"chat","authority_fence":7}"#,
    );
    assert_json(RequestFrame::PreparedAgentStatus(request.clone()), literal);
    assert_json(
        ResponseFrame::PreparedAgentStatus(PreparedAgentStatus {
            sandbox_id: request.sandbox_id,
            generation: request.generation,
            home_identity: request.home_identity,
            boot_id: request.boot_id,
            workspace_id: request.workspace_id,
            slot: request.slot,
            open_rt_op_id: request.open_rt_op_id,
            conversation_id: request.conversation_id,
            authority_fence: request.authority_fence,
        }),
        literal,
    );
}

#[test]
fn tool_proxy_status() {
    let request = ToolProxyRequest {
        sandbox_id: "sandbox".into(),
        generation: 2,
        endpoint: "https://example.test/".into(),
        credential_generation: 3,
    };
    assert_json(
        RequestFrame::ToolProxyStatus(request.clone()),
        concat!(
            r#"{"t":"tool_proxy_status","sandbox_id":"sandbox","generation":2,"#,
            r#""endpoint":"https://example.test/","credential_generation":3}"#,
        ),
    );
    assert_json(
        ResponseFrame::ToolProxyStatus(ToolProxyStatus {
            request,
            boot_id: "boot".into(),
        }),
        concat!(
            r#"{"t":"tool_proxy_status","request":{"sandbox_id":"sandbox","generation":2,"#,
            r#""endpoint":"https://example.test/","credential_generation":3},"boot_id":"boot"}"#,
        ),
    );
}

#[test]
fn resources_and_failure() {
    assert_json(RequestFrame::Resources, r#"{"t":"resources"}"#);
    assert_json(
        ResponseFrame::Resources(ResourceReading {
            uptime_ms: 1,
            cpu_usage_usec: Some(2),
            cpu_millis_limit: Some(3),
            memory_bytes_used: Some(4),
            memory_bytes_limit: Some(5),
            memory_bytes_peak: Some(6),
            stall_permille: Some(7),
            ceiling_hits: Some(8),
            allocation_failures: Some(9),
            kills: Some(10),
            received_bytes: Some(11),
            sent_bytes: Some(12),
        }),
        concat!(
            r#"{"t":"resources","uptimeMs":1,"cpuUsageUsec":2,"cpuMillisLimit":3,"memoryBytesUsed":4,"#,
            r#""memoryBytesLimit":5,"memoryBytesPeak":6,"stallPermille":7,"ceilingHits":8,"#,
            r#""allocationFailures":9,"kills":10,"receivedBytes":11,"sentBytes":12}"#,
        ),
    );
    assert_json(
        ResponseFrame::Failure(WireFailure {
            operation: WireOperation::Resources,
            code: "busy".into(),
            detail: "retry".into(),
            retryable: true,
        }),
        r#"{"t":"failure","operation":"resources","code":"busy","detail":"retry","retryable":true}"#,
    );
}

#[test]
fn cache_skill_archive() {
    assert_json(
        RequestFrame::CacheSkillArchive(SkillArchive {
            sha256: "digest".into(),
            bytes: vec![97],
        }),
        r#"{"t":"cache_skill_archive","sha256":"digest","bytes":[97]}"#,
    );
    assert_json(
        ResponseFrame::CacheSkillArchive {
            sha256: "digest".into(),
        },
        r#"{"t":"cache_skill_archive","sha256":"digest"}"#,
    );
}

#[test]
fn upload_agent_attachment() {
    assert_json(
        RequestFrame::UploadAgentAttachment(AgentAttachmentUpload {
            request: AgentAttachmentRequest {
                sandbox_id: "sandbox".into(),
                runtime_generation: 2,
                boot_id: "boot".into(),
                agent_id: AgentSlot::new("agent-1"),
                attachment_id: "item".into(),
                name: "note".into(),
                media_type: "text/plain".into(),
                size_bytes: 1,
                sha256: "digest".into(),
            },
            content_base64: "YQ==".into(),
        }),
        concat!(
            r#"{"t":"upload_agent_attachment","request":{"sandbox_id":"sandbox","runtime_generation":2,"boot_id":"boot","#,
            r#""agent_id":"agent-1","attachment_id":"item","name":"note","media_type":"text/plain","size_bytes":1,"#,
            r#""sha256":"digest"},"content_base64":"YQ=="}"#,
        ),
    );
    assert_json(
        ResponseFrame::UploadAgentAttachment(AgentAttachmentReceipt {
            attachment_id: "item".into(),
            agent_id: AgentSlot::new("agent-1"),
            path: "note".into(),
            size_bytes: 1,
            sha256: "digest".into(),
        }),
        concat!(
            r#"{"t":"upload_agent_attachment","attachment_id":"item","agent_id":"agent-1","#,
            r#""path":"note","size_bytes":1,"sha256":"digest"}"#,
        ),
    );
}

#[test]
fn list_and_read_agent_files() {
    assert_json(
        RequestFrame::ListAgentFiles(AgentFileListRequest {
            owner_access: false,
            protected_paths: vec!["reserved".into()],
            sandbox_id: "sandbox".into(),
            runtime_generation: 2,
            boot_id: "boot".into(),
            path: "".into(),
        }),
        concat!(
            r#"{"t":"list_agent_files","owner_access":false,"protected_paths":["reserved"],"sandbox_id":"sandbox","#,
            r#""runtime_generation":2,"boot_id":"boot","path":""}"#,
        ),
    );
    assert_json(
        ResponseFrame::ListAgentFiles(AgentFileListReceipt {
            path: "".into(),
            entries: vec![AgentFileEntry {
                path: "note".into(),
                name: "note".into(),
                kind: AgentFileKind::File,
                size_bytes: 1,
                sha256: Some("digest".into()),
                hidden: false,
            }],
        }),
        concat!(
            r#"{"t":"list_agent_files","path":"","entries":[{"path":"note","name":"note","kind":"file","#,
            r#""size_bytes":1,"sha256":"digest","hidden":false}]}"#,
        ),
    );
    assert_json(
        RequestFrame::ReadAgentFile(AgentFileReadRequest {
            owner_access: true,
            protected_paths: vec![],
            sandbox_id: "sandbox".into(),
            runtime_generation: 2,
            boot_id: "boot".into(),
            home_identity: Some("home".into()),
            path: "note".into(),
            max_bytes: 32,
        }),
        concat!(
            r#"{"t":"read_agent_file","owner_access":true,"protected_paths":[],"sandbox_id":"sandbox","#,
            r#""runtime_generation":2,"boot_id":"boot","home_identity":"home","path":"note","max_bytes":32}"#,
        ),
    );
    assert_json(
        ResponseFrame::ReadAgentFile(AgentFileReadReceipt {
            path: "note".into(),
            size_bytes: 1,
            sha256: "digest".into(),
            content_base64: "YQ==".into(),
        }),
        r#"{"t":"read_agent_file","path":"note","size_bytes":1,"sha256":"digest","content_base64":"YQ=="}"#,
    );
}

#[test]
fn write_rename_and_delete_agent_files() {
    assert_json(
        RequestFrame::WriteAgentFile(AgentFileWriteRequest {
            owner_access: true,
            protected_paths: vec![],
            sandbox_id: "sandbox".into(),
            runtime_generation: 2,
            boot_id: "boot".into(),
            path: "note".into(),
            expected_sha256: None,
            content_base64: "YQ==".into(),
            directory: false,
        }),
        concat!(
            r#"{"t":"write_agent_file","owner_access":true,"protected_paths":[],"sandbox_id":"sandbox","#,
            r#""runtime_generation":2,"boot_id":"boot","path":"note","expected_sha256":null,"#,
            r#""content_base64":"YQ==","directory":false}"#,
        ),
    );
    assert_json(
        ResponseFrame::WriteAgentFile(AgentFileWriteReceipt {
            path: "note".into(),
            size_bytes: 1,
            sha256: "digest".into(),
        }),
        r#"{"t":"write_agent_file","path":"note","size_bytes":1,"sha256":"digest"}"#,
    );
    assert_json(
        RequestFrame::RenameAgentFile(AgentFileRenameRequest {
            owner_access: true,
            protected_paths: vec![],
            sandbox_id: "sandbox".into(),
            runtime_generation: 2,
            boot_id: "boot".into(),
            path: "note".into(),
            new_path: "renamed".into(),
        }),
        concat!(
            r#"{"t":"rename_agent_file","owner_access":true,"protected_paths":[],"sandbox_id":"sandbox","#,
            r#""runtime_generation":2,"boot_id":"boot","path":"note","new_path":"renamed"}"#,
        ),
    );
    assert_json(
        ResponseFrame::RenameAgentFile(AgentFileRenameReceipt {
            path: "note".into(),
            new_path: "renamed".into(),
        }),
        r#"{"t":"rename_agent_file","path":"note","new_path":"renamed"}"#,
    );
    assert_json(
        RequestFrame::DeleteAgentFile(AgentFileDeleteRequest {
            owner_access: true,
            protected_paths: vec![],
            sandbox_id: "sandbox".into(),
            runtime_generation: 2,
            boot_id: "boot".into(),
            path: "renamed".into(),
            recursive: false,
        }),
        concat!(
            r#"{"t":"delete_agent_file","owner_access":true,"protected_paths":[],"sandbox_id":"sandbox","#,
            r#""runtime_generation":2,"boot_id":"boot","path":"renamed","recursive":false}"#,
        ),
    );
    assert_json(
        ResponseFrame::DeleteAgentFile(AgentFileDeleteReceipt {
            path: "renamed".into(),
            deleted: true,
        }),
        r#"{"t":"delete_agent_file","path":"renamed","deleted":true}"#,
    );
}

#[test]
fn browser() {
    assert_json(
        AgentRef {
            agent_id: AgentSlot::new("agent-1"),
        },
        r#"{"agent_id":"agent-1"}"#,
    );
    assert_json(
        RequestFrame::Browser(BrowserRequest {
            sandbox_id: "sandbox".into(),
            runtime_generation: 2,
            boot_id: "boot".into(),
            agent_id: AgentSlot::new("agent-1"),
            operation: BrowserOperation::Observe,
            observer: Some("viewer".into()),
            context_id: Some("context".into()),
        }),
        concat!(
            r#"{"t":"browser","sandbox_id":"sandbox","runtime_generation":2,"boot_id":"boot","#,
            r#""agent_id":"agent-1","operation":"observe","observer":"viewer","context_id":"context"}"#,
        ),
    );
    assert_json(
        ResponseFrame::Browser(BrowserReceipt {
            agent_id: AgentSlot::new("agent-1"),
            boot_id: "boot".into(),
            observation: BrowserObservation {
                address: Some("about:blank".into()),
                state: BrowserState::Live,
                context_id: Some("context".into()),
                location: "Blank page".into(),
                frame: Some(BrowserFrame {
                    sequence: 1,
                    captured_at: "now".into(),
                    media_type: "image/jpeg".into(),
                    width: 1280,
                    height: 720,
                    data: "/9j/".into(),
                }),
                observers: 1,
                captures: 1,
                bytes: 3,
                min_interval_ms: 1000,
                fresh_for_ms: 3000,
                max_frame_bytes: 262144,
                max_observers: 16,
            },
        }),
        concat!(
            r#"{"t":"browser","agent_id":"agent-1","boot_id":"boot","observation":{"address":"about:blank","#,
            r#""state":"live","context_id":"context","location":"Blank page","frame":{"sequence":1,"#,
            r#""captured_at":"now","media_type":"image/jpeg","width":1280,"height":720,"data":"/9j/"},"#,
            r#""observers":1,"captures":1,"bytes":3,"min_interval_ms":1000,"fresh_for_ms":3000,"#,
            r#""max_frame_bytes":262144,"max_observers":16}}"#,
        ),
    );
}

#[test]
fn browser_control() {
    assert_json(
        RequestFrame::BrowserControl(BrowserControlRequest {
            sandbox_id: "sandbox".into(),
            runtime_generation: 2,
            boot_id: "boot".into(),
            agent_id: AgentSlot::new("agent-1"),
            context_id: Some("context".into()),
            actor: "viewer".into(),
            client_id: "client".into(),
            command: BrowserControlCommand::Input,
            operation_id: Some("op".into()),
            expected_revision: Some(4),
            lease_token: None,
            input: Some(BrowserInput::Click { x: 1, y: 2 }),
        }),
        concat!(
            r#"{"t":"browser_control","sandbox_id":"sandbox","runtime_generation":2,"boot_id":"boot","#,
            r#""agent_id":"agent-1","context_id":"context","actor":"viewer","client_id":"client","command":"input","#,
            r#""operation_id":"op","expected_revision":4,"lease_token":null,"input":{"kind":"click","x":1,"y":2}}"#,
        ),
    );
    assert_json(
        ResponseFrame::BrowserControl(BrowserControlReceipt {
            agent_id: AgentSlot::new("agent-1"),
            boot_id: "boot".into(),
            context_id: "context".into(),
            control: BrowserControlStatus {
                state: BrowserControlState::Agent,
                revision: 5,
                client_id: None,
                lease_token: None,
                expires_at: None,
                lease_duration_ms: 15000,
                operation_id: Some("op".into()),
                operation_revision: Some(5),
                audit: vec![BrowserControlAudit {
                    revision: 5,
                    kind: "input".into(),
                    actor: "viewer".into(),
                    client_id: "client".into(),
                    operation_id: Some("op".into()),
                    at: "now".into(),
                }],
                audit_truncated_before: None,
            },
        }),
        concat!(
            r#"{"t":"browser_control","agent_id":"agent-1","boot_id":"boot","context_id":"context","#,
            r#""control":{"state":"agent","revision":5,"client_id":null,"lease_token":null,"expires_at":null,"#,
            r#""lease_duration_ms":15000,"operation_id":"op","operation_revision":5,"audit":[{"revision":5,"#,
            r#""kind":"input","actor":"viewer","client_id":"client","operation_id":"op","at":"now"}],"#,
            r#""audit_truncated_before":null}}"#,
        ),
    );
}
