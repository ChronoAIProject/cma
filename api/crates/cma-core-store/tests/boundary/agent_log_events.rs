//! One sample of every stored event, for the functions that name an event for a proved rule.
use cma_sandbox_domain::lease::MajorOpKind;
use layer2_core::{
    ids::{WorkspaceId, WorktreeId},
    sandbox::{
        AgentLogKind, AgentOperationDelivery, AgentOperationKind, AgentPreparationStage,
        AgentRuntimeMetadata, AgentSkillInstallStatus, AgentStatus, ExternalApprovalResolution,
        FirstMessageDelivery, RecordedToolOutput, TypedFailure,
    },
};

/// An event kind without a sample does not compile, because the match names every kind.
macro_rules! events {
    ($($kind:ident { $($field:ident: $value:expr),* $(,)? })*) => {
        pub fn every_event() -> Vec<(&'static str, AgentLogKind)> {
            vec![$((stringify!($kind), AgentLogKind::$kind { $($field: $value),* })),*]
        }

        fn kind_name(event: &AgentLogKind) -> &'static str {
            match event {
                $(AgentLogKind::$kind { .. } => stringify!($kind),)*
            }
        }
    };
}

fn failure() -> TypedFailure {
    TypedFailure {
        class: "class".into(),
        detail: "detail".into(),
    }
}

fn output() -> RecordedToolOutput {
    RecordedToolOutput {
        text: "output".into(),
        truncated: false,
    }
}

// Every Turn and generation has its own number, so that a swapped event is seen.
events! {
    Created { workspace_id: WorkspaceId("wks_fixture".into()), worktree_id: WorktreeId("wtr_fixture".into()) }
    ConversationOpened { conversation_id: " conversation ".into(), runtime_generation: 21 }
    RuntimeGenerationRetired { previous_generation: 22, runtime_generation: 23 }
    SkillInstallationChanged { skill_id: "skill".into(), status: AgentSkillInstallStatus::Installed }
    InitialPreparationFailed { stage: AgentPreparationStage::InstallSkill, failure: failure() }
    LifecycleCapacityExhausted { failure: failure() }
    ControlOperationFailed { op_kind: MajorOpKind::StopAgent, op_id: "op".into(), originating_fence: 1, failure: failure() }
    TurnStarted { turn_sequence: 11, model: None, origin_key: None }
    TurnMetadataSet { turn_sequence: 12, metadata: Default::default() }
    OwnerMessage { content: "owner".into() }
    AgentMessage { content: "agent".into() }
    AgentMessageDelta { offset: 0, content: "delta".into() }
    TurnCompleted { turn_sequence: 13 }
    TurnFailed { turn_sequence: 14, failure: failure() }
    TurnInterrupted { turn_sequence: 15 }
    ToolCallStarted { call_id: "call".into(), title: "title".into(), kind: "kind".into(), status: "status".into() }
    ToolCallUpdated { call_id: "call".into(), status: "status".into(), title: None, output: None }
    ToolOutputReported { call_id: "call".into(), output: output() }
    ToolExitCodeReported { call_id: "call".into(), exit_code: 0 }
    ApprovalRequested { approval_id: "approval".into(), action: None, detail: None, runtime_locator: None }
    ApprovalResolved { approval_id: "approval".into(), decision: "decision".into() }
    ExternalApprovalRequested { approval_id: "approval".into(), provider: "provider".into(), turn_sequence: 16, revision: 1, waiting_since: "since".into(), deadline_at: "deadline".into() }
    ExternalApprovalResolved { approval_id: "approval".into(), provider: "provider".into(), turn_sequence: 17, revision: 1, resolution: ExternalApprovalResolution::Approved }
    OperationDeliveryChanged { operation_sequence: 1, operation: AgentOperationKind::Steer, state: AgentOperationDelivery::DispatchFenced }
    Usage { input_tokens: 1, output_tokens: 1, context_used: 1, context_window: None }
    RuntimeMetadataChanged { metadata: AgentRuntimeMetadata::default() }
    UsageUpdated { input_tokens: 1, output_tokens: 1, context_used: 1, context_window: None, turn_sequence: Some(18), turn_input_tokens: 1, turn_output_tokens: 1 }
    ModeChanged { mode: "mode".into() }
    PlanSet { entries: Vec::new() }
    ConfigOptionsSet { options: Vec::new() }
    AvailableCommandsSet { commands: Vec::new() }
    ConversationGap { frames: 1 }
    SignInRequired { url: "url".into(), code: None, message: None }
    StatusChanged { from: AgentStatus::Ready, to: AgentStatus::Working }
    FirstMessageChanged { state: FirstMessageDelivery::Queued, recovery_generation: 1 }
    TitleSet { title: "title".into(), source: "user".into() }
    Stopped { reason: "reason".into() }
    Deleted {}
    Historical { payload: serde_json::Value::Null, preparation_failure: None }
}

/// Compare what a function names each event with one written table. A kind outside the table must give `other`.
pub fn assert_names(named: impl Fn(&AgentLogKind) -> String, table: &[(&str, &str)], other: &str) {
    let events = every_event();
    for (kind, _) in table {
        assert!(
            events.iter().any(|(name, _)| name == kind),
            "unknown {kind}"
        );
    }
    for (kind, event) in &events {
        let expected = table
            .iter()
            .find(|(name, _)| name == kind)
            .map_or(other, |(_, expected)| expected);
        assert_eq!(named(event), expected, "{kind}");
    }
}

#[test]
fn every_sample_is_the_event_it_is_listed_as() {
    for (name, event) in every_event() {
        assert_eq!(kind_name(&event), name);
    }
}
