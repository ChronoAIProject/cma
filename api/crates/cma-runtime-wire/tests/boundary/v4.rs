use std::fmt::Debug;

use cma_runtime_wire::{owner_protocol::*, wire::v4::*, ConversationId};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{error::Category, Value};

use cma_runtime_wire::wire::{AgentRef, WireFailure, WireOperation};

fn canonical<T: Debug + DeserializeOwned + Serialize>(bytes: &str) -> T {
    let message: T = serde_json::from_slice(bytes.as_bytes()).unwrap();
    assert_eq!(serde_json::to_vec(&message).unwrap(), bytes.as_bytes());
    message
}

fn rejects<T: Debug + DeserializeOwned>(bytes: &[u8], reason: &str) {
    let error = serde_json::from_slice::<T>(bytes).unwrap_err();
    assert_eq!(error.classify(), Category::Data);
    assert!(error.to_string().contains(reason), "{error}");
}

fn strict<T: Debug + DeserializeOwned + Serialize>(bytes: &str, required: &str) -> T {
    let message = canonical::<T>(bytes);
    let mut object: Value = serde_json::from_str(bytes).unwrap();
    object["unexpected"] = Value::Bool(true);
    rejects::<T>(&serde_json::to_vec(&object).unwrap(), "unknown field");
    object
        .as_object_mut()
        .unwrap()
        .remove("unexpected")
        .unwrap();
    object.as_object_mut().unwrap().remove(required).unwrap();
    rejects::<T>(
        &serde_json::to_vec(&object).unwrap(),
        &format!("missing field `{required}`"),
    );
    message
}

#[test]
fn route_names_and_refusal_status_are_stable() {
    assert_eq!(
        [
            BOOTSTRAP_RUNTIME_PATH,
            BOOTSTRAP_PREPARED_RUNTIME_PATH,
            INITIALIZE_WORKSPACE_PATH,
            REMOVE_WORKSPACE_PATH,
            OPEN_AGENT_COMPLETE_PATH,
            OPEN_AGENT_NOTICE_PATH,
            PURGE_AGENT_SLOT_PATH,
            RESTORE_AND_REOPEN_BATCH_PATH,
            SANDBOX_OWNER_CHALLENGE_PATH,
            SANDBOX_OWNER_CONFIRM_PATH,
            SANDBOX_OWNER_WATERMARK_PATH,
            SANDBOX_OWNER_REVOKE_PATH,
        ],
        [
            "/runtime/bootstrap",
            "/runtime/bootstrap/prepared",
            "/runtime/workspaces/initialize",
            "/runtime/workspaces/remove",
            "/runtime/agents/open-complete",
            "/runtime/agents/open-notice",
            "/runtime/agents/{slot}/purge",
            "/runtime/restore-reopen-batch",
            "/runtime/manager-ownership/challenge",
            "/runtime/manager-ownership/confirm",
            "/runtime/manager-ownership/watermark",
            "/runtime/manager-ownership/revoke",
        ]
    );
    assert_eq!(INITIALIZE_WORKSPACE_DISCARDED_STATUS.as_u16(), 422);
    assert_eq!(OWNER_PROTOCOL_VERSION, 1);
    assert_eq!(OWNER_HEADER, "x-cma-manager-ownership");
    assert_eq!(RECEIVER_LEASE_MS, 10_000);
    assert_eq!(SANDBOX_OWNER_HEADER, "x-cma-sandbox-ownership");
    assert_eq!(SANDBOX_RECEIVER_LEASE_MS, 1_000);
}

#[test]
fn wire_operation_tags_and_failure_keep_v4_spelling() {
    use WireOperation::*;
    for (operation, bytes) in [
        (BrowserControl, r#""browser_control""#),
        (Browser, r#""browser""#),
        (UploadAgentAttachment, r#""upload_agent_attachment""#),
        (ListAgentFiles, r#""list_agent_files""#),
        (ReadAgentFile, r#""read_agent_file""#),
        (WriteAgentFile, r#""write_agent_file""#),
        (DeleteAgentFile, r#""delete_agent_file""#),
        (RenameAgentFile, r#""rename_agent_file""#),
        (CacheSkillArchive, r#""cache_skill_archive""#),
        (RuntimeStatus, r#""runtime_status""#),
        (PreparedAgentStatus, r#""prepared_agent_status""#),
        (ToolProxyStatus, r#""tool_proxy_status""#),
        (Resources, r#""resources""#),
    ] {
        assert_eq!(canonical::<WireOperation>(bytes), operation);
    }
    rejects::<WireOperation>(br#""future_operation""#, "unknown variant");
    strict::<AgentRef>(r#"{"agent_id":"fixture-agent"}"#, "agent_id");
    let failure = strict::<WireFailure>(
        r#"{"operation":"read_agent_file","code":"missing","detail":"file missing","retryable":false}"#,
        "retryable",
    );
    assert_eq!(failure.operation, ReadAgentFile);
    assert!(!failure.retryable);
}

#[test]
fn ownership_and_mutation_authority_frames_keep_exact_bytes() {
    let challenge = strict::<OwnerChallenge>(
        r#"{"protocol":1,"nonce":"example","valid_for_ms":1000}"#,
        "nonce",
    );
    assert_eq!(challenge.valid_for_ms, 1000);
    let runtime = strict::<RuntimeIdentity>(
        r#"{"sandbox_id":"s","generation":18446744073709551615,"home_identity":"h","boot_id":"b"}"#,
        "generation",
    );
    assert_eq!(runtime.generation, u64::MAX);
    let provenance = strict::<MutationProvenance>(
        r#"{"originating_fence":1,"runtime":{"sandbox_id":"s","generation":2,"home_identity":"h","boot_id":"b"}}"#,
        "originating_fence",
    );
    assert_eq!(provenance.workspace_id, None);
    canonical::<MutationProvenance>(
        r#"{"originating_fence":1,"runtime":{"sandbox_id":"s","generation":2,"home_identity":"h","boot_id":"b"},"workspace_id":"w"}"#,
    );
    let refusal = strict::<MutationRefusal>(
        r#"{"code":"stale_fence","current_fence":18446744073709551615}"#,
        "current_fence",
    );
    assert_eq!(
        refusal,
        MutationRefusal::StaleFence {
            current_fence: u64::MAX
        }
    );
    rejects::<MutationRefusal>(
        br#"{"code":"future_refusal","current_fence":0}"#,
        "unknown variant",
    );
}

#[test]
fn bootstrap_frames_keep_install_bounds_and_legacy_optional_fields() {
    let commands = strict::<CommandPlan>(
        r#"{"commands":["true"],"timeout_s":18446744073709551615,"total_timeout_s":0,"output_limit":4294967295}"#,
        "output_limit",
    );
    assert_eq!(
        (commands.timeout_seconds, commands.output_limit_bytes),
        (u64::MAX, u32::MAX)
    );
    rejects::<CommandPlan>(
        br#"{"commands":[],"timeout_s":1,"total_timeout_s":2,"output_limit":4294967296}"#,
        "invalid value",
    );
    let credential = strict::<CredentialPlan>(r#"{"value":"synthetic"}"#, "value");
    assert_eq!(credential.custody_generation, None);
    assert!(credential.github_route.is_none());
    strict::<WorkspacePlan>(
        r#"{"workspace_id":"w","name":"repo","source":{"type":"init"},"clone_depth":0}"#,
        "clone_depth",
    );
    strict::<PublishedWorkspace>(
        r#"{"workspace_id":"w","name":"repo","path":"/example/repo","resolved_commit":"commit"}"#,
        "resolved_commit",
    );
    strict::<BootstrapRuntimePayload>(
        r#"{"rt_op_id":"op","credential":{"value":"synthetic"},"install":{"commands":[],"timeout_s":1,"total_timeout_s":2,"output_limit":3},"default_workspace":{"workspace_id":"w","name":"repo","source":{"type":"init"},"clone_depth":0}}"#,
        "rt_op_id",
    );
    strict::<BootstrapRuntimeReceipt>(
        r#"{"rt_op_id":"op","default_workspace":{"workspace_id":"w","name":"repo","path":"/example/repo","resolved_commit":"commit"},"install_commands":[]}"#,
        "rt_op_id",
    );
    strict::<BootstrapPreparedRuntimePayload>(
        r#"{"rt_op_id":"op","install":{"commands":[],"timeout_s":1,"total_timeout_s":2,"output_limit":3}}"#,
        "rt_op_id",
    );
    strict::<BootstrapPreparedRuntimeReceipt>(
        r#"{"rt_op_id":"op","install_request_sha256":"hash","install_commands":[]}"#,
        "rt_op_id",
    );
}

#[test]
fn workspace_frames_keep_checkpoint_refusal_and_final_receipt_shapes() {
    strict::<InitializeWorkspacePayload>(
        r#"{"rt_op_id":"op","workspace":{"workspace_id":"w","name":"repo","source":{"type":"init"},"clone_depth":0},"setup":{"commands":[],"timeout_s":1,"total_timeout_s":2,"output_limit":3}}"#,
        "rt_op_id",
    );
    strict::<InitializeWorkspaceCheckpoint>(
        r#"{"rt_op_id":"op","stage":"setup_done","resolved_commit":"commit"}"#,
        "stage",
    );
    assert_eq!(
        canonical::<InitializeWorkspaceStage>(r#""cloned""#),
        InitializeWorkspaceStage::Cloned
    );
    assert_eq!(
        canonical::<InitializeWorkspaceStage>(r#""published""#),
        InitializeWorkspaceStage::Published
    );
    rejects::<InitializeWorkspaceStage>(br#""future_stage""#, "unknown variant");
    strict::<InitializeWorkspaceReceipt>(
        r#"{"rt_op_id":"op","workspace":{"workspace_id":"w","name":"repo","path":"/example/repo","resolved_commit":"commit"},"setup_commands":[]}"#,
        "rt_op_id",
    );
    strict::<InitializeWorkspaceFailureEvidence>(
        r#"{"rt_op_id":"op","workspace_id":"w","name":"repo","authority_fence":1,"reason":"discarded"}"#,
        "reason",
    );
    strict::<InitializeWorkspaceFailureResponse>(
        r#"{"code":"workspace_initialize_discarded","rt_op_id":"op","workspace_id":"w","name":"repo","authority_fence":1,"reason":"discarded"}"#,
        "rt_op_id",
    );
    strict::<RemoveWorkspacePayload>(
        r#"{"rt_op_id":"op","workspace_id":"w","name":"repo","agent_slots":["a"]}"#,
        "agent_slots",
    );
    strict::<RemoveWorkspaceReceipt>(r#"{"rt_op_id":"op","workspace_id":"w"}"#, "workspace_id");
}

#[test]
fn agent_open_frames_keep_defaults_and_opaque_process_plan() {
    let target = strict::<WorktreeTarget>(r#"{"workspace":"repo","name":"tree"}"#, "workspace");
    assert_eq!(target.name, "tree");
    let resources = strict::<AgentResourcePlan>(
        r#"{"agent_id":"a","worktree":{"workspace":"repo","name":"tree"},"base":"main","files":[],"symlinks":[],"skills":[]}"#,
        "agent_id",
    );
    let retained: AgentResourcePlan = serde_json::from_slice(
        br#"{"agent_id":"a","worktree":{"workspace":"repo","name":"tree"},"base":"main"}"#,
    )
    .unwrap();
    assert_eq!(retained, resources);
    strict::<PreparedAgentResources>(
        r#"{"agent_id":"a","worktree_path":"/example/tree","branch":"tree","base_commit":"commit","home":"/example/home"}"#,
        "home",
    );
    let launch =
        strict::<AgentProcessPlan>(r#"{"program":"example","args":[],"env":{}}"#, "program");
    let retained: AgentProcessPlan = serde_json::from_slice(br#"{"program":"example"}"#).unwrap();
    assert_eq!(retained, launch);
    strict::<OpenAgentCompletePayload>(
        r#"{"rt_op_id":"op","resources":{"agent_id":"a","worktree":{"workspace":"repo","name":"tree"},"base":"main","files":[],"symlinks":[],"skills":[]},"launch":{"program":"example","args":[],"env":{}}}"#,
        "rt_op_id",
    );
    let complete = strict::<OpenAgentCompleteReceipt>(
        r#"{"rt_op_id":"op","resources":{"agent_id":"a","worktree_path":"/example/tree","branch":"tree","base_commit":"commit","home":"/example/home"},"conversation_id":"c"}"#,
        "conversation_id",
    );
    let evidence = complete.evidence();
    assert_eq!(evidence.rt_op_id, "op");
    assert!(std::ptr::eq(evidence.resources, &complete.resources));
    assert_eq!(evidence.resources.agent_id.as_str(), "a");
    assert_eq!(evidence.resources.worktree_path, "/example/tree");
    assert_eq!(evidence.resources.branch, "tree");
    assert_eq!(evidence.resources.base_commit, "commit");
    assert_eq!(evidence.resources.home, "/example/home");
    assert_eq!(evidence.conversation_id, "c");
    let reply = strict::<OpenAgentCompleteResponse>(
        r#"{"authority_fence":29,"receipt":{"rt_op_id":"open-29","resources":{"agent_id":"b","worktree_path":"/example/other","branch":"other","base_commit":"old","home":"/example/other-home"},"conversation_id":" café "}}"#,
        "authority_fence",
    );
    let evidence = open_completion_evidence(&reply);
    assert_eq!(evidence.authority_fence, 29);
    assert_eq!(evidence.receipt.rt_op_id, "open-29");
    assert!(std::ptr::eq(
        evidence.receipt.rt_op_id,
        reply.receipt.rt_op_id.as_str()
    ));
    assert!(std::ptr::eq(
        evidence.receipt.resources,
        &reply.receipt.resources
    ));
    assert_eq!(evidence.receipt.conversation_id, " café ");
    assert!(std::ptr::eq(
        evidence.receipt.conversation_id,
        reply.receipt.conversation_id.0.as_ref()
    ));
    strict::<ReadOpenAgentNoticePayload>(r#"{"rt_op_id":"op","slot":"a"}"#, "slot");
    strict::<ReadOpenAgentNoticeReceipt>(r#"{"rt_op_id":"op","notice":null}"#, "rt_op_id");
    canonical::<ReadOpenAgentNoticeReceipt>(
        r#"{"rt_op_id":"op","notice":{"url":"https://example.test/","code":"example","message":null}}"#,
    );
    let notice = strict::<OpenAgentSignInNotice>(
        r#"{"url":"https://example.test/","code":null,"message":null}"#,
        "url",
    );
    assert_eq!(notice.code, None);
    let optional: OpenAgentSignInNotice =
        serde_json::from_slice(br#"{"url":"https://example.test/"}"#).unwrap();
    assert_eq!(optional, notice);
}

#[test]
fn retained_agent_frames_keep_purge_and_reopen_outcomes() {
    let purge = strict::<PurgeAgentSlotPayload>(r#"{"rt_op_id":"op","slot":"a"}"#, "slot");
    assert_eq!(purge.worktree, None);
    canonical::<PurgeAgentSlotPayload>(
        r#"{"rt_op_id":"op","slot":"a","worktree":{"workspace":"repo","name":"tree"}}"#,
    );
    strict::<PurgeAgentSlotReceipt>(r#"{"rt_op_id":"op","slot":"a"}"#, "slot");
    strict::<ReopenAgent>(
        r#"{"agent_id":"a","conversation_id":"c","cwd":"/example/tree","home":"/example/home","launch":{"program":"example","args":[],"env":{}}}"#,
        "conversation_id",
    );
    strict::<Reopened>(
        r#"{"agent_id":"a","conversation_id":"c"}"#,
        "conversation_id",
    );
    strict::<AgentFault>(
        r#"{"agent_id":"a","code":"unavailable","detail":"example"}"#,
        "code",
    );
    strict::<AgentReopenOutcome>(
        r#"{"type":"reopened","agent_id":"a","conversation_id":"c"}"#,
        "conversation_id",
    );
    strict::<AgentReopenOutcome>(
        r#"{"type":"agent_fault","agent_id":"a","code":"unavailable","detail":"example"}"#,
        "detail",
    );
    strict::<RetainedDirectoryTombstone>(
        r#"{"home_identity":"h","incarnation_id":"i","path":"/example/tree"}"#,
        "incarnation_id",
    );
    strict::<RestoreAndReopenBatchPayload>(
        r#"{"rt_op_id":"op","credential":{"value":"synthetic"},"pending_dir_tombstones":[{"home_identity":"h","incarnation_id":"i","path":"/example/retired"}],"agents":[{"agent_id":"a","conversation_id":"c","cwd":"/example/tree","home":"/example/home","launch":{"program":"example","args":[],"env":{}}}]}"#,
        "pending_dir_tombstones",
    );
    strict::<RestoreAndReopenBatchReceipt>(
        r#"{"rt_op_id":"op","agents":[{"type":"reopened","agent_id":"a","conversation_id":"c"},{"type":"agent_fault","agent_id":"b","code":"unavailable","detail":"example"}]}"#,
        "agents",
    );
}

#[test]
fn control_frames_keep_request_and_receipt_shapes() {
    strict::<PrepareAgentResourcesPayload>(
        r#"{"rt_op_id":"op","credential":{"value":"synthetic"},"resources":{"agent_id":"a","worktree":{"workspace":"repo","name":"tree"},"base":"main","files":[],"symlinks":[],"skills":[]},"conversation_id":"c","launch":{"program":"example","args":[],"env":{}}}"#,
        "conversation_id",
    );
    strict::<PrepareAgentResourcesReceipt>(
        r#"{"rt_op_id":"op","resources":{"agent_id":"a","worktree_path":"/example/tree","branch":"tree","base_commit":"commit","home":"/example/home"},"conversation_id":"c","output_stream_id":"00000000-0000-0000-0000-000000000001"}"#,
        "output_stream_id",
    );
    strict::<RestartAgentPayload>(
        r#"{"rt_op_id":"op","agent":{"agent_id":"a","conversation_id":"c","cwd":"/example/tree","home":"/example/home","launch":{"program":"example","args":[],"env":{}}}}"#,
        "agent",
    );
    strict::<RestartAgentReceipt>(
        r#"{"rt_op_id":"op","reopened":{"agent_id":"a","conversation_id":"c"}}"#,
        "reopened",
    );
    strict::<StopAgentPayload>(r#"{"rt_op_id":"op","slot":"a"}"#, "slot");
    strict::<StopAgentReceipt>(
        r#"{"rt_op_id":"op","slot":"a","live_processes":4294967295}"#,
        "live_processes",
    );
    rejects::<StopAgentReceipt>(
        br#"{"rt_op_id":"op","slot":"a","live_processes":4294967296}"#,
        "invalid value",
    );
    strict::<InstallSkillPayload>(
        r#"{"rt_op_id":"op","install":{"operation_id":"op","request_sha256":"hash","agent_id":"a","skill":{"id":"review","archive_sha256":"hash","source_url":"https://example.test/skill"}}}"#,
        "install",
    );
    strict::<InstallSkillReceipt>(
        r#"{"rt_op_id":"op","installed":{"operation_id":"op","request_sha256":"hash","agent_id":"a","skill_id":"review","archive_sha256":"hash"}}"#,
        "installed",
    );
    strict::<RotateCredentialPayload>(
        r#"{"rt_op_id":"op","credential":{"value":"synthetic","custody_generation":1}}"#,
        "credential",
    );
    strict::<RotateCredentialReceipt>(r#"{"rt_op_id":"op","installed":true}"#, "installed");
}

#[test]
fn wire_diagnostics_preserve_retained_fields() {
    let commands = canonical::<CommandPlan>(
        r#"{"commands":["fixture command"],"timeout_s":8,"total_timeout_s":20,"output_limit":128}"#,
    );
    assert_eq!(
        format!("{commands:?}"),
        "CommandPlan { command_count: 1, timeout_seconds: 8, total_timeout_seconds: 20, output_limit_bytes: 128 }"
    );
    let resources: AgentResourcePlan = serde_json::from_str(
        r#"{"agent_id":"a","worktree":{"workspace":"repo","name":"tree"},"base":"private-base"}"#,
    )
    .unwrap();
    assert_eq!(
        format!("{resources:?}"),
        r#"AgentResourcePlan { agent_id: AgentSlot("a"), worktree: WorktreeTarget { workspace: "repo", name: "tree" }, .. }"#
    );
    let process: AgentProcessPlan = serde_json::from_str(
        r#"{"program":"fixture","args":["fixture-arg"],"env":{"VAR":"fixture-value"}}"#,
    )
    .unwrap();
    assert_eq!(format!("{process:?}"), "AgentProcessPlan { .. }");
    let notice: OpenAgentSignInNotice =
        serde_json::from_str(r#"{"url":"https://example.test/","code":"fixture-code"}"#).unwrap();
    assert_eq!(format!("{notice:?}"), "OpenAgentSignInNotice { .. }");
}

#[test]
fn fenced_requests_keep_transport_fields_and_startup_tool_shape() {
    let bare = strict::<StopAgentRequest>(
        r#"{"authority_fence":1,"request":{"rt_op_id":"stop","slot":"a"}}"#,
        "authority_fence",
    );
    assert_eq!(bare, StopAgentRequest::new(1, bare.request.clone()));
    let fenced = strict::<RotateCredentialRequest>(
        r#"{"authority_fence":18446744073709551615,"request":{"rt_op_id":"rotate","credential":{"value":"fixture"}},"provenance":{"originating_fence":11,"runtime":{"sandbox_id":"s","generation":2,"home_identity":"home","boot_id":"boot"}}}"#,
        "request",
    );
    assert_eq!(
        fenced,
        RotateCredentialRequest::new_v4(
            u64::MAX,
            fenced.request.clone(),
            fenced.provenance.clone().unwrap(),
        )
    );
    canonical::<ControlRequest>(
        r#"{"t":"stop_agent","d":{"authority_fence":1,"request":{"rt_op_id":"stop","slot":"a"}}}"#,
    );
    rejects::<StopAgentRequest>(
        br#"{"authority_fence":18446744073709551616,"request":{"rt_op_id":"stop","slot":"a"}}"#,
        "expected u64",
    );

    let tool = strict::<AgentStartupAccessTool>(
        r#"{"endpoint":"https://fixture.example/api/v1/agent-tools","credential":"cma_at_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#,
        "credential",
    );
    assert_eq!(format!("{tool:?}"), "AgentStartupAccessTool(<protected>)");
    let valid = tool.mcp_server().unwrap();
    assert_eq!(valid["type"], "http");
    assert_eq!(valid["name"], "cma_access");
    assert_eq!(valid["url"], "https://fixture.example/api/v1/agent-tools");
    assert_eq!(valid["headers"][0]["name"], "Authorization");
    assert_eq!(
        valid["headers"][0]["value"],
        "Bearer cma_at_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    );
    let mut request = bare;
    request.startup_access_tool = Some(tool);
    assert_eq!(
        serde_json::to_string(&request).unwrap(),
        r#"{"authority_fence":1,"request":{"rt_op_id":"stop","slot":"a"},"startup_access_tool":{"endpoint":"https://fixture.example/api/v1/agent-tools","credential":"cma_at_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}"#
    );
    let invalid = AgentStartupAccessTool::new(
        "http://fixture.example/api/v1/agent-tools".into(),
        "cma_at_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
    );
    assert_eq!(invalid.mcp_server(), Err(StartupAccessToolRefusal));
}

#[test]
fn reopen_receipt_binds_every_ordered_slot_and_conversation() {
    use cma_runtime_wire::runtime_bootstrap::validate_reopen_batch_receipt;
    use cma_runtime_wire::runtime_failure::WireValueError as AdapterError;

    let payload = canonical::<RestoreAndReopenBatchPayload>(
        r#"{"rt_op_id":"op","credential":{"value":"synthetic"},"pending_dir_tombstones":[],"agents":[{"agent_id":"a","conversation_id":"first","cwd":"/a","home":"/a","launch":{"program":"agent","args":[],"env":{}}},{"agent_id":"b","conversation_id":"second","cwd":"/b","home":"/b","launch":{"program":"agent","args":[],"env":{}}}]}"#,
    );
    let receipt = canonical::<RestoreAndReopenBatchReceipt>(
        r#"{"rt_op_id":"op","agents":[{"type":"reopened","agent_id":"a","conversation_id":"first"},{"type":"agent_fault","agent_id":"b","code":"unavailable","detail":"example"}]}"#,
    );
    let request = RestoreAndReopenBatchRequest::new(7, payload);
    let response = RestoreAndReopenBatchResponse::new(7, receipt);
    let reject = |request: &RestoreAndReopenBatchRequest,
                  response: &RestoreAndReopenBatchResponse| {
        assert!(matches!(
            validate_reopen_batch_receipt(request, response),
            Err(AdapterError::Rejected(message)) if message == "runtime reopen receipt does not match the admitted batch"
        ));
    };
    assert!(validate_reopen_batch_receipt(&request, &response).is_ok());
    let mut other = response.clone();
    other.authority_fence += 1;
    reject(&request, &other);
    other = response.clone();
    other.receipt.rt_op_id = "foreign".into();
    reject(&request, &other);
    other = response.clone();
    other.receipt.agents.pop();
    reject(&request, &other);
    other = response.clone();
    other
        .receipt
        .agents
        .push(response.receipt.agents[0].clone());
    reject(&request, &other);
    other = response.clone();
    other.receipt.agents.swap(0, 1);
    reject(&request, &other);
    other = response.clone();
    let AgentReopenOutcome::Reopened(first) = &mut other.receipt.agents[0] else {
        unreachable!()
    };
    first.conversation_id = request.request.agents[1].conversation_id.clone();
    reject(&request, &other);
    other = response.clone();
    let AgentReopenOutcome::AgentFault(fault) = &mut other.receipt.agents[1] else {
        unreachable!()
    };
    fault.agent_id = request.request.agents[0].agent_id.clone();
    reject(&request, &other);
    let mut duplicate = request.clone();
    duplicate.request.agents[1].agent_id = request.request.agents[0].agent_id.clone();
    reject(&duplicate, &other);

    let mut empty = request.clone();
    empty.request.agents.clear();
    other.receipt.agents.clear();
    assert!(validate_reopen_batch_receipt(&empty, &other).is_ok());
}
