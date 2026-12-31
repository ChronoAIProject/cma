use super::{
    log_document, read_entry, turn_log_document, HistoricalEvent, StoredAction, StoredAgentLogEntry,
};
use cma_kit_mongo::record_bson;
use layer2_core::ids::{AgentId, WorkspaceId, WorktreeId};
use layer2_core::sandbox::{lifecycle::MajorOpKind, *};
use mongodb::bson::{doc, Bson, Document};
use std::collections::BTreeMap;

const NOW: &str = "2026-09-05T00:00:00Z";

fn from_bytes(fixture: &Document) -> Document {
    Document::from_reader(fixture.to_vec().unwrap().as_slice()).unwrap()
}

#[track_caller]
fn assert_bytes(label: &str, actual: Document, fixture: &Document) {
    let written = actual.to_vec().unwrap();
    let expected = fixture.to_vec().unwrap();
    if written != expected {
        let offset = written
            .iter()
            .zip(&expected)
            .position(|(a, b)| a != b)
            .unwrap_or(written.len().min(expected.len()));
        let start = offset.saturating_sub(4);
        let end = offset + 20;
        panic!(
            "{label} BSON differs at byte {offset} (hex from {start})\nexpected {:02x?}\n  actual {:02x?}",
            &expected[start..end.min(expected.len())],
            &written[start..end.min(written.len())],
        );
    }
}

fn failure() -> TypedFailure {
    TypedFailure {
        class: "fixture_failure".into(),
        detail: "synthetic detail".into(),
    }
}

// Tie each tag literal to a constructed variant and require an exhaustive pattern.
macro_rules! tags {
    ($ty:ident { $($variant:ident => $tag:literal),+ $(,)? }) => {{
        let spelling = |value: &$ty| match value { $($ty::$variant => $tag,)+ };
        [$({ let value = $ty::$variant; let tag = spelling(&value); (value, tag) }),+]
    }};
}

macro_rules! verify_tags {
    ($($ty:ident { $($variant:ident => $tag:literal),+ $(,)? }),+ $(,)?) => {
        $(for (value, tag) in tags!($ty { $($variant => $tag),+ }) {
            assert_eq!(record_bson(&value).unwrap(), Bson::String(tag.into()));
            assert_eq!(mongodb::bson::deserialize_from_bson::<$ty>(tag.into()).unwrap(), value);
        })+
    };
}

const AGENT_ID: &str = "agt_format_pin";
const APPENDED_AT: &str = "2026-09-05T00:00:01Z";

fn row(kind: Document) -> Document {
    doc! {
        "_id": "agt_format_pin:00000000000000000001",
        "document_schema_version": 1_i64,
        "agent_id": AGENT_ID,
        "seq": 1_i64,
        "record": {"agent_id": AGENT_ID, "seq": 1_i64, "appended_at": APPENDED_AT, "kind": kind},
    }
}

fn check(kind: AgentLogKind, expected: Document) {
    let entry = AgentLogEntry {
        agent_id: AgentId(AGENT_ID.into()),
        seq: 1,
        appended_at: APPENDED_AT.into(),
        kind,
    };
    let label = expected.get_str("type").unwrap().to_owned();
    let fixture = row(expected);
    assert_bytes(&label, log_document(&entry).unwrap(), &fixture);
    assert_eq!(read_entry(&from_bytes(&fixture)).unwrap(), entry, "{label}");
}

// Generate the exhaustive match and the actual byte checks from the same cases.
// A new variant leaves the match incomplete. A new field breaks its constructor.
macro_rules! events {
    ($($name:ident { $($fields:tt)* } => $wire:expr,)+) => {{
        let _exhaustive = |kind: &AgentLogKind| match kind {
            $(AgentLogKind::$name { .. } => (),)+
            AgentLogKind::Deleted | AgentLogKind::Historical { .. } => (),
        };
        $(check(AgentLogKind::$name { $($fields)* }, $wire);)+
    }};
}

#[test]
fn every_agent_log_kind_has_an_ordered_bson_case() {
    events! {
        Created { workspace_id: WorkspaceId("wsp_format_pin".into()), worktree_id: WorktreeId("wtr_format_pin".into()) } =>
            doc! {"type": "created", "workspace_id": "wsp_format_pin", "worktree_id": "wtr_format_pin"},
        ConversationOpened { conversation_id: "conv_format_pin".into(), runtime_generation: 2 } =>
            doc! {"type": "conversation_opened", "conversation_id": "conv_format_pin", "runtime_generation": 2_i64},
        RuntimeGenerationRetired { previous_generation: 1, runtime_generation: 2 } =>
            doc! {"type": "runtime_generation_retired", "previous_generation": 1_i64, "runtime_generation": 2_i64},
        SkillInstallationChanged { skill_id: "skill-format".into(), status: AgentSkillInstallStatus::Installed } =>
            doc! {"type": "skill_installation_changed", "skill_id": "skill-format", "status": "installed"},
        InitialPreparationFailed { stage: AgentPreparationStage::InstallSkill, failure: failure() } =>
            doc! {"type": "initial_preparation_failed", "stage": "install_skill", "failure":{"class": "fixture_failure", "detail": "synthetic detail"}},
        LifecycleCapacityExhausted { failure: failure() } =>
            doc! {"type": "lifecycle_capacity_exhausted", "failure":{"class": "fixture_failure", "detail": "synthetic detail"}},
        ControlOperationFailed { op_kind: MajorOpKind::PauseSandbox, op_id: "op_format_pin".into(), originating_fence: 3, failure: failure() } =>
            doc! {"type": "control_operation_failed", "op_kind": "pause_sandbox", "op_id": "op_format_pin", "originating_fence":3_i64, "failure":{"class": "fixture_failure", "detail": "synthetic detail"}},
        TurnStarted { turn_sequence: 1, model: None, origin_key: None } =>
            doc! {"type": "turn_started", "turn_sequence": 1_i64},
        TurnMetadataSet { turn_sequence: 1, metadata: BTreeMap::from([("mode".into(), "fixture".into())]) } =>
            doc! {"type": "turn_metadata_set", "turn_sequence": 1_i64, "metadata":{"mode": "fixture"}},
        OwnerMessage { content: "hello".into() } =>
            doc! {"type": "owner_message", "content": "hello"},
        AgentMessage { content: "world".into() } =>
            doc! {"type": "agent_message", "content": "world"},
        AgentMessageDelta { offset: 2, content: "suffix".into() } =>
            doc! {"type": "agent_message_delta", "offset": 2_i64, "content": "suffix"},
        TurnCompleted { turn_sequence: 1 } =>
            doc! {"type": "turn_completed", "turn_sequence": 1_i64},
        TurnFailed { turn_sequence: 1, failure: failure() } =>
            doc! {"type": "turn_failed", "turn_sequence": 1_i64, "failure":{"class": "fixture_failure", "detail": "synthetic detail"}},
        TurnInterrupted { turn_sequence: 1 } =>
            doc! {"type": "turn_interrupted", "turn_sequence": 1_i64},
        ToolCallStarted { call_id: "call-format".into(), title: "fixture tool".into(), kind: "shell".into(), status: "running".into() } =>
            doc! {"type": "tool_call_started", "call_id": "call-format", "title": "fixture tool", "kind": "shell", "status": "running"},
        ToolCallUpdated { call_id: "call-format".into(), status: "completed".into(), title: None, output: None } =>
            doc! {"type": "tool_call_updated", "call_id": "call-format", "status": "completed"},
        ToolOutputReported { call_id: "call-format".into(), output: RecordedToolOutput { text: "tool output".into(), truncated: false } } =>
            doc! {"type": "tool_output_reported", "call_id": "call-format", "output":{"text": "tool output", "truncated":false}},
        ToolExitCodeReported { call_id: "call-format".into(), exit_code: 0 } =>
            doc! {"type": "tool_exit_code_reported", "call_id": "call-format", "exit_code":0_i32},
        ApprovalRequested { approval_id: "approval-format".into(), action: None, detail: None, runtime_locator: None } =>
            doc! {"type": "approval_requested", "approval_id": "approval-format"},
        ApprovalResolved { approval_id: "approval-format".into(), decision: "allow".into() } =>
            doc! {"type": "approval_resolved", "approval_id": "approval-format", "decision": "allow"},
        ExternalApprovalRequested { approval_id: "approval-format".into(), provider: "fixture-provider".into(), turn_sequence: 1, revision: 2, waiting_since: NOW.into(), deadline_at: "2026-09-05T00:05:00Z".into() } =>
            doc! {"type": "external_approval_requested", "approval_id": "approval-format", "provider": "fixture-provider", "turn_sequence": 1_i64, "revision": 2_i64, "waiting_since":NOW, "deadline_at": "2026-09-05T00:05:00Z"},
        ExternalApprovalResolved { approval_id: "approval-format".into(), provider: "fixture-provider".into(), turn_sequence: 1, revision: 2, resolution: ExternalApprovalResolution::Approved } =>
            doc! {"type": "external_approval_resolved", "approval_id": "approval-format", "provider": "fixture-provider", "turn_sequence": 1_i64, "revision": 2_i64, "resolution": "approved"},
        OperationDeliveryChanged { operation_sequence: 1, operation: AgentOperationKind::SendMessage, state: AgentOperationDelivery::ExecutionObserved } =>
            doc! {"type": "operation_delivery_changed", "operation_sequence": 1_i64, "operation": "send_message", "state": "execution_observed"},
        Usage { input_tokens: 10, output_tokens: 20, context_used: 30, context_window: None } =>
            doc! {"type": "usage", "input_tokens": 10_i64, "output_tokens": 20_i64, "context_used":30_i64},
        RuntimeMetadataChanged { metadata: AgentRuntimeMetadata::default() } =>
            doc! {"type": "runtime_metadata_changed", "metadata":{}},
        UsageUpdated { input_tokens: 10, output_tokens: 20, context_used: 30, context_window: Some(40), turn_sequence: Some(1), turn_input_tokens: 5, turn_output_tokens: 6 } =>
            doc! {"type": "usage_updated", "input_tokens": 10_i64, "output_tokens": 20_i64, "context_used":30_i64, "context_window":40_i64, "turn_sequence": 1_i64, "turn_input_tokens":5_i64, "turn_output_tokens":6_i64},
        ModeChanged { mode: "fixture-mode".into() } =>
            doc! {"type": "mode_changed", "mode": "fixture-mode"},
        PlanSet { entries: vec![AgentPlanStep { title: "step".into(), status: "in_progress".into() }] } =>
            doc! {"type": "plan_set", "entries":[{"title": "step", "status": "in_progress"}]},
        ConfigOptionsSet { options: vec![AgentConfigOption { id: "option".into(), name: "Option".into(), kind: "string".into() }] } =>
            doc! {"type": "config_options_set", "options":[{"id": "option", "name": "Option", "kind": "string"}]},
        AvailableCommandsSet { commands: vec![AgentAvailableCommand { name: "fixture".into(), description: "Fixture command".into() }] } =>
            doc! {"type": "available_commands_set", "commands":[{"name": "fixture", "description": "Fixture command"}]},
        ConversationGap { frames: 2 } =>
            doc! {"type": "conversation_gap", "frames": 2_i64},
        SignInRequired { url: "https://example.invalid/sign-in".into(), code: None, message: None } =>
            doc! {"type": "sign_in_required", "url": "https://example.invalid/sign-in"},
        StatusChanged { from: AgentStatus::Starting, to: AgentStatus::Ready } =>
            doc! {"type": "status_changed", "from": "starting", "to": "ready"},
        FirstMessageChanged { state: FirstMessageDelivery::Completed, recovery_generation: 2 } =>
            doc! {"type": "first_message_changed", "state": "completed", "recovery_generation": 2_i64},
        TitleSet { title: "Fixture title".into(), source: "owner".into() } =>
            doc! {"type": "title_set", "title": "Fixture title", "source": "owner"},
        Stopped { reason: "fixture stop".into() } =>
            doc! {"type": "stopped", "reason": "fixture stop"},
    }
    check(AgentLogKind::Deleted, doc! {"type": "deleted"});
}

#[test]
fn optional_event_fields_distinguish_omission_null_and_empty_values() {
    use AgentLogKind::*;
    check(
        TurnStarted {
            turn_sequence: 1,
            model: Some("".into()),
            origin_key: Some("fixture".into()),
        },
        doc! {"type":"turn_started", "turn_sequence":1_i64, "model":"", "origin_key":"fixture"},
    );
    check(
        ToolCallUpdated {
            call_id: "call".into(),
            status: "done".into(),
            title: Some("tool".into()),
            output: Some(RecordedToolOutput {
                text: "result".into(),
                truncated: true,
            }),
        },
        doc! {"type":"tool_call_updated", "call_id":"call", "status":"done", "title":"tool",
        "output":{"text":"result","truncated":true}},
    );
    check(
        ApprovalRequested {
            approval_id: "id".into(),
            action: Some("edit".into()),
            detail: Some("line".into()),
            runtime_locator: Some("fixture".into()),
        },
        doc! {"type":"approval_requested", "approval_id":"id", "action":"edit", "detail":"line", "runtime_locator":"fixture"},
    );
    check(
        Usage {
            input_tokens: 10,
            output_tokens: 20,
            context_used: 30,
            context_window: Some(40),
        },
        doc! {"type":"usage","input_tokens":10_i64,"output_tokens":20_i64,"context_used":30_i64,"context_window":40_i64},
    );
    check(
        UsageUpdated {
            input_tokens: 10,
            output_tokens: 20,
            context_used: 30,
            context_window: None,
            turn_sequence: None,
            turn_input_tokens: 5,
            turn_output_tokens: 6,
        },
        doc! {"type":"usage_updated","input_tokens":10_i64,"output_tokens":20_i64,"context_used":30_i64,
        "context_window":null,"turn_sequence":null,"turn_input_tokens":5_i64,"turn_output_tokens":6_i64},
    );
    check(
        RuntimeMetadataChanged {
            metadata: AgentRuntimeMetadata {
                working_directory: Some("folder".into()),
                description: Some("test".into()),
                description_source: Some(AgentDescriptionSource::PromptPreview),
                description_is_setup_preview: true,
            },
        },
        doc! {"type":"runtime_metadata_changed","metadata":{"working_directory":"folder","description":"test",
        "description_source":"prompt_preview","description_is_setup_preview":true}},
    );
    check(
        SignInRequired {
            url: "fixture".into(),
            code: Some("sample".into()),
            message: Some("prompt".into()),
        },
        doc! {"type":"sign_in_required","url":"fixture","code":"sample","message":"prompt"},
    );
}

#[test]
fn turn_index_has_a_string_id_and_long_ordinal() {
    let entry = AgentLogEntry {
        agent_id: AgentId(AGENT_ID.into()),
        seq: 1,
        appended_at: APPENDED_AT.into(),
        kind: AgentLogKind::TurnStarted {
            turn_sequence: 1,
            model: None,
            origin_key: None,
        },
    };
    let mut fixture = row(doc! {"type":"turn_started", "turn_sequence":1_i64});
    fixture.insert("turn_id", "1");
    fixture.insert("seq_no", 1_i64);
    assert_bytes(
        "turn index",
        turn_log_document(&entry, &mut None).unwrap(),
        &fixture,
    );
    assert_eq!(read_entry(&from_bytes(&fixture)).unwrap(), entry);
    fixture.insert("seq_no", 1_i32);
    assert_eq!(read_entry(&from_bytes(&fixture)).unwrap(), entry);
}

#[test]
fn retained_actions_decode_to_the_full_historical_value() {
    use AgentPreparationStage::*;
    for (action, step) in tags!(StoredAction {
        WaitForWorkspace=>"wait_for_workspace", AddWorktree=>"add_worktree",
        MaterializeHome=>"materialize_home", InstallSkill=>"install_skill", OpenConversation=>"open_conversation",
        PublishReady=>"publish_ready", PublishConnection=>"publish_connection", DispatchFirstMessage=>"dispatch_first_message",
        FenceInteraction=>"fence_interaction", CloseProcess=>"close_process", PublishStopped=>"publish_stopped",
        EnsureProcessClosed=>"ensure_process_closed", RemoveHome=>"remove_home", RemoveWorktree=>"remove_worktree",
        PublishDeleted=>"publish_deleted", RestartConversation=>"restart_conversation", RestartTeardown=>"restart_teardown", None=>"none",
    }) {
        let stage = match action {
            StoredAction::WaitForWorkspace => Some(WaitForWorkspace),
            StoredAction::AddWorktree => Some(AddWorktree),
            StoredAction::MaterializeHome => Some(MaterializeHome),
            StoredAction::InstallSkill => Some(InstallSkill),
            StoredAction::OpenConversation => Some(OpenConversation),
            StoredAction::PublishReady => Some(PublishReady),
            _ => None,
        };
        for failed in [false, true] {
            let tag = if failed {
                "work_step_failed"
            } else {
                "work_step_completed"
            };
            let mut payload = serde_json::json!({"type":tag,"step":step});
            let mut stored = doc! {"type":tag, "step":step};
            if failed {
                payload["failure"] =
                    serde_json::json!({"class":"fixture_failure","detail":"synthetic detail"});
                stored.insert(
                    "failure",
                    doc! {"class":"fixture_failure","detail":"synthetic detail"},
                );
            }
            // Destructure the private reader shapes here so an added defaulted
            // field or a new historical event cannot pass the corpus unnoticed.
            let StoredAgentLogEntry {
                agent_id: _,
                seq: _,
                appended_at: _,
                kind,
            } = mongodb::bson::deserialize_from_document(
                row(stored.clone()).get_document("record").unwrap().clone(),
            )
            .unwrap();
            let event: HistoricalEvent = mongodb::bson::deserialize_from_document(kind).unwrap();
            let decoded = match event {
                HistoricalEvent::WorkStepCompleted { _step } => {
                    assert!(!failed);
                    _step
                }
                HistoricalEvent::WorkStepFailed {
                    step,
                    failure: cause,
                } => {
                    assert!(failed);
                    assert_eq!(cause, failure());
                    step
                }
            };
            assert_eq!(
                std::mem::discriminant(&decoded),
                std::mem::discriminant(&action)
            );
            let kind = AgentLogKind::Historical {
                payload,
                preparation_failure: stage.filter(|_| failed).map(|s| (s, failure())),
            };
            check(kind, stored);
        }
    }
}

#[test]
fn nested_event_tags_are_exhaustive() {
    verify_tags! {
        AgentDescriptionSource {ProviderTitle=>"provider_title", PromptPreview=>"prompt_preview"},
        AgentSkillInstallStatus {Pending=>"pending",Installed=>"installed",Failed=>"failed"},
        AgentPreparationStage {WaitForWorkspace=>"wait_for_workspace",AddWorktree=>"add_worktree",
            MaterializeHome=>"materialize_home",InstallSkill=>"install_skill",OpenConversation=>"open_conversation",PublishReady=>"publish_ready"},
        AgentStatus {Starting=>"starting", Ready=>"ready",Working=>"working",WaitingApproval=>"waiting_approval",
            Paused=>"paused",Stopping=>"stopping",Stopped=>"stopped",Restarting=>"restarting",Deleting=>"deleting",Failed=>"failed",Deleted=>"deleted"},
        ExternalApprovalResolution {Approved=>"approved",Denied=>"denied",Expired=>"expired",Disconnected=>"disconnected",
            TimedOut=>"timed_out",Cancelled=>"cancelled"},
        AgentOperationKind {SendMessage=>"send_message",Steer=>"steer",Interrupt=>"interrupt",
            AnswerApproval=>"answer_approval",UpdateSettings=>"update_settings",RefreshContext=>"refresh_context"},
        AgentOperationDelivery {DispatchFenced=>"dispatch_fenced",WriteConfirmed=>"write_confirmed",ExecutionObserved=>"execution_observed",
            PreWriteFailed=>"pre_write_failed",RecoveryRequired=>"recovery_required",RuntimeLost=>"runtime_lost"},
        FirstMessageDelivery {Queued=>"queued",DispatchFenced=>"dispatch_fenced",WriteConfirmed=>"write_confirmed",
            ExecutionObserved=>"execution_observed",Completed=>"completed",Failed=>"failed",RecoveryRequired=>"recovery_required"},
    }
}
