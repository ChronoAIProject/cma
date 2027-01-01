use cma_conversation_service::operation_admission::rules::*;
use cma_conversation_types::sandbox::agent_io::AgentInputOrder;
use cma_conversation_types::sandbox::AgentApprovalDecision;
use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;
use cma_sandbox_domain::{agent_operation_error::AgentOperationError, capabilities::RuntimeCapability};
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;

#[test]
fn runtime_approval_preserves_all_three_choices() {
    for (decision, expected) in [
        (AgentApprovalDecision::Allow, "allow"),
        (AgentApprovalDecision::Deny, "deny"),
        (AgentApprovalDecision::Abort, "abort"),
    ] {
        assert_eq!(approval_runtime_value(decision, "allow", "deny", "abort"), expected);
    }
}

#[test]
fn operation_agent_read_preserves_the_stored_value_or_absence() {
    assert_eq!(operation_agent_read(Some((43, "original owner"))), Ok((43, "original owner")));
    assert_eq!(operation_agent_read(None::<u64>), Err(()));
}

#[test]
fn trigger_claim_requires_a_current_ready_agent_without_dispatch() {
    assert!(trigger_readiness_current(Some(1)));
    assert!(!trigger_readiness_current(Some(0)));
    assert!(!trigger_readiness_current(None));
    assert!(trigger_ready_without_dispatch(AgentStatus::Ready, None::<u64>));
    assert!(!trigger_ready_without_dispatch(AgentStatus::Ready, Some(17)));
    assert!(!trigger_ready_without_dispatch(AgentStatus::Working, None::<u64>));
}

#[test]
fn control_dispatch_requires_the_original_receipt() {
    assert_eq!(control_dispatch_result(Some((7, "accepted"))), Ok((7, "accepted")));
    assert_eq!(control_dispatch_result(None::<u64>), Err("a control or linear input was incorrectly queued"));
}

#[test]
fn only_claimed_missing_or_stale_attachments_recover() {
    for (refusal, recover_when_claimed) in [
        (AttachmentRefusal::Missing, true),
        (AttachmentRefusal::StaleGeneration, true),
        (AttachmentRefusal::Unavailable, false),
    ] {
        assert_eq!(recover_runtime_attachment(Some(7), refusal), recover_when_claimed);
        assert!(!recover_runtime_attachment(None::<u64>, refusal));
    }
}

#[test]
fn active_turn_presence_and_usable_sequence_are_distinct() {
    assert!(no_recorded_turn(None));
    assert!(!no_recorded_turn(Some(0)));
    assert!(!no_recorded_turn(Some(u64::MAX)));
    assert_eq!(positive_active_turn(None), None);
    assert_eq!(positive_active_turn(Some(0)), None);
    assert_eq!(positive_active_turn(Some(u64::MAX)), Some(u64::MAX));
}

#[test]
fn runtime_and_message_require_exact_content() {
    assert!(!agent_text_content(" \n\t\u{2003}"));
    assert!(agent_text_content("\u{2003}x"));
    assert!(agent_message_valid("é", 2));
    assert!(!agent_message_valid("é", 1));
    assert!(!agent_message_valid("", 0));
    assert_eq!(runtime_coordinates(None, None), Err(MissingRuntime::Conversation));
    assert_eq!(runtime_coordinates(Some("\u{2003}"), None), Err(MissingRuntime::Conversation));
    assert_eq!(runtime_coordinates(Some(" a "), None), Err(MissingRuntime::Generation));
    assert_eq!(runtime_coordinates(Some(" a "), Some(0)), Err(MissingRuntime::Generation));
    assert_eq!(runtime_coordinates(Some(" a "), Some(3)), Ok((" a ", 3)));
}

#[test]
fn ordinary_message_admission_preserves_direct_and_queue_refusals() {
    assert_eq!(message_status(AgentStatus::Ready), Some(MessageStatus::Ready));
    assert_eq!(message_status(AgentStatus::Paused), Some(MessageStatus::Paused));
    assert_eq!(message_status(AgentStatus::Working), None);
    assert_eq!(
        message_dispatch(MessageStatus::Ready, false, true, 1, true),
        MessageDispatch::Direct,
    );
    assert_eq!(
        message_dispatch(MessageStatus::Ready, true, false, 0, false),
        MessageDispatch::Queue,
    );
    assert_eq!(
        message_dispatch(MessageStatus::Paused, false, true, 1, true),
        MessageDispatch::FundingCheckpoint,
    );
    assert_eq!(
        message_dispatch(MessageStatus::Paused, false, false, 0, true),
        MessageDispatch::QueueMetadata,
    );
    assert_eq!(
        message_dispatch(MessageStatus::Paused, false, false, 1, false),
        MessageDispatch::QueueMetadata,
    );
}

#[test]
fn paused_queue_preserves_refusal_and_limit() {
    assert_eq!(queue_admission(Some(&27), 64, 64), QueueAdmission::RefuseClaim);
    assert_eq!(queue_admission::<u64>(None, 63, 64), QueueAdmission::Admit);
    assert_eq!(queue_admission::<u64>(None, 64, 64), QueueAdmission::Full(64));
    assert_eq!(queue_admission::<u64>(None, 65, 64), QueueAdmission::Full(64));
    assert_eq!(queue_admission::<u64>(None, 0, 0), QueueAdmission::Full(0));
}

#[test]
fn command_admission_preserves_evidence_and_order() {
    assert_eq!(
        command_evidence(CommandEvidence::ExternalEvent, Some(&"source"), None::<&u64>),
        Err("external events require durable command execution")
    );
    assert_eq!(
        command_evidence(CommandEvidence::TaskAcceptance, Some(&"task"), None::<&u64>),
        Err("task acceptance requires durable admission")
    );
    assert_eq!(
        command_evidence(CommandEvidence::ExternalEvent, None::<&&str>, None::<&u64>),
        Ok(())
    );
    assert_eq!(
        command_evidence(CommandEvidence::TaskAcceptance, Some(&"task"), Some(&7u64)),
        Ok(())
    );
    assert_eq!(message_route(AgentInputOrder::Append), MessageRoute::Submit);
    assert_eq!(
        message_route(AgentInputOrder::InterruptAfterTurn { turn_sequence: 7 }),
        MessageRoute::Submit
    );
    assert_eq!(
        message_route(AgentInputOrder::AfterLatestTurn { turn_sequence: 7 }),
        MessageRoute::Refuse("conditional input requires durable admission")
    );
    assert_eq!(
        message_route(AgentInputOrder::AfterTurn { turn_sequence: None }),
        MessageRoute::Linear(None)
    );
    assert_eq!(
        message_route(AgentInputOrder::AfterTurn { turn_sequence: Some(23) }),
        MessageRoute::Linear(Some(23))
    );
}

#[test]
fn operation_admission_keeps_refusal_precedence() {
    let current = [AgentStatus::Working, AgentStatus::WaitingApproval];
    assert_eq!(
        active_turn(AgentStatus::Ready, &current, None),
        ActiveTurn::RefuseStatus
    );
    assert_eq!(
        active_turn(AgentStatus::Working, &current, Some(0)),
        ActiveTurn::NoTurn
    );
    assert_eq!(
        active_turn(AgentStatus::WaitingApproval, &current, Some(8)),
        ActiveTurn::Current(8)
    );
    let fenced = Some((7, AgentOperationDelivery::DispatchFenced));
    let recovering = Some((8, AgentOperationDelivery::RecoveryRequired));
    assert_eq!(operation_available(&[], None), DispatchGate::Available);
    assert_eq!(
        operation_available(&[], fenced),
        DispatchGate::InProgress(7)
    );
    assert_eq!(
        operation_available(&[], recovering),
        DispatchGate::RecoveryRequired(8)
    );
    let pending = [
        AgentSkillInstallStatus::Pending,
        AgentSkillInstallStatus::Installed,
    ];
    assert_eq!(
        operation_available(&pending, fenced),
        DispatchGate::SkillPending
    );
    assert_eq!(
        operation_available(&pending, recovering),
        DispatchGate::SkillPending
    );

    use FirstMessageBoundary::{Dispatch, Terminal};
    use FirstMessageDelivery::*;
    for (delivery, terminal, dispatch) in [
        (None, None, None),
        (Some(Queued), Some(Queued), Some(Queued)),
        (
            Some(DispatchFenced),
            Some(DispatchFenced),
            Some(DispatchFenced),
        ),
        (Some(WriteConfirmed), Some(WriteConfirmed), None),
        (Some(ExecutionObserved), Some(ExecutionObserved), None),
        (Some(Completed), None, None),
        (Some(Failed), None, None),
        (
            Some(RecoveryRequired),
            Some(RecoveryRequired),
            Some(RecoveryRequired),
        ),
    ] {
        assert_eq!(first_message_reservation(Terminal, delivery), terminal);
        assert_eq!(first_message_reservation(Dispatch, delivery), dispatch);
    }
}

#[test]
fn settings_and_title_keep_the_original_revision_and_refusal_order() {
    use cma_conversation_service::operation_admission::rules::{
        preference_title, preferences_revision, AgentStatus, PreferenceTitle,
    };

    assert!(preferences_revision(8, None, None));
    assert!(preferences_revision(8, Some(8), Some(8)));
    assert!(!preferences_revision(8, Some(7), Some(8)));
    assert!(!preferences_revision(8, Some(8), Some(7)));
    assert_eq!(
        preference_title(Some("same"), "same", AgentStatus::Stopped, None, u64::MAX),
        PreferenceTitle::Keep,
    );
    assert_eq!(
        preference_title(Some("old"), "new", AgentStatus::Stopped, None, u64::MAX),
        PreferenceTitle::StatusConflict,
    );
    assert_eq!(
        preference_title(Some("old"), "new", AgentStatus::Ready, None, 5),
        PreferenceTitle::StatusConflict,
    );
    assert_eq!(
        preference_title(Some("old"), "new", AgentStatus::Ready, Some(2), 5),
        PreferenceTitle::Write(6),
    );
    assert_eq!(
        preference_title(None, "new", AgentStatus::Ready, Some(2), u64::MAX),
        PreferenceTitle::Overflow,
    );
}

#[test]
fn interrupt_resumes_only_from_waiting_approval() {
    use cma_conversation_service::operation_admission::rules::{interrupt_status, AgentStatus};

    assert_eq!(interrupt_status(AgentStatus::WaitingApproval), Some(AgentStatus::Working));
    assert_eq!(interrupt_status(AgentStatus::Working), None);
    assert_eq!(interrupt_status(AgentStatus::Ready), None);
}

#[test]
fn pending_approval_preserves_first_row_and_store_count() {
    use cma_conversation_service::operation_admission::rules::{pending_approval, ApprovalEntry};

    let first = ApprovalEntry {
        id: "requested",
        action: Some("read"),
        detail: None,
        locator: Some("first"),
    };
    let second = ApprovalEntry {
        id: "requested",
        action: None,
        detail: Some("later"),
        locator: Some("second"),
    };
    let other = ApprovalEntry { id: "other", ..first };
    assert_eq!(
        pending_approval("requested", &[None, Some(other), Some(first), Some(second)]),
        Some((first, true))
    );
    assert_eq!(pending_approval("requested", &[Some(first), None]), Some((first, true)));
    assert_eq!(pending_approval("requested", &[Some(first)]), Some((first, false)));
    assert_eq!(pending_approval("requested", &[Some(other), None]), None);
    assert_eq!(pending_approval("requested ", &[Some(first)]), None);
}

#[test]
fn only_abort_bypasses_approval_credit() {
    use cma_conversation_service::operation_admission::rules::approval_requires_credit;
    use cma_conversation_types::sandbox::AgentApprovalDecision::{Abort, Allow, Deny};

    assert!(approval_requires_credit(Allow));
    assert!(approval_requires_credit(Deny));
    assert!(!approval_requires_credit(Abort));
}

#[test]
fn message_effect_requires_its_original_claim() {
    use cma_conversation_service::operation_admission::rules::claimed_message_effect;

    let request = 29u16;
    let claim = 83u64;
    assert_eq!(claimed_message_effect(Some(&request), None::<&u64>), Err(()));
    assert_eq!(claimed_message_effect(None::<&u16>, Some(&claim)), Ok(None));
    assert_eq!(claimed_message_effect(None::<&u16>, None::<&u64>), Ok(None));
    let exact = claimed_message_effect(Some(&request), Some(&claim)).unwrap().unwrap();
    assert!(std::ptr::eq(exact.0, &request));
    assert!(std::ptr::eq(exact.1, &claim));
}

#[test]
fn capability_result_keeps_exact_refusal() {
    assert_eq!(capability_operation_result(Ok(())), Ok(()));
    for capability in [
        RuntimeCapability::Conversation,
        RuntimeCapability::Snapshot,
        RuntimeCapability::Steer,
        RuntimeCapability::Interrupt,
        RuntimeCapability::Usage,
        RuntimeCapability::Resources,
    ] {
        assert_eq!(
            capability_operation_result(Err(capability)),
            Err(AgentOperationError::CapabilityUnsupported { capability }),
        );
    }
}

#[test]
fn approval_id_refusal_keeps_original_text() {
    for valid in ["approval-17", " 승인 ", &"é".repeat(256)] {
        assert_eq!(approval_id_operation_result(valid), Ok(()));
    }
    let expected = AgentOperationError::InvalidRequest("invalid agent.operation.intent".into());
    for invalid in ["", " ", "a\u{9f}", &"é".repeat(257)] {
        assert_eq!(approval_id_operation_result(invalid), Err(expected.clone()));
    }
}
