#[test]
fn managed_refresh_dispatches_only_after_the_original_admission() {
    use cma_conversation_service::managed_refresh::rules::{
        refresh_commit, refresh_parent, RefreshAdmission, RefreshCommit,
    };

    assert_eq!(refresh_parent("original guard", false), Some("original guard"));
    assert_eq!(refresh_parent("original guard", true), None);
    assert_eq!(refresh_commit::<&str>(Ok(())), RefreshCommit::Dispatch);
    assert_eq!(refresh_commit::<&str>(Err(RefreshAdmission::Conflict)), RefreshCommit::Retry);
    assert_eq!(
        refresh_commit(Err(RefreshAdmission::Refused("store unavailable"))),
        RefreshCommit::Return("store unavailable"),
    );
}

#[test]
fn managed_refresh_keeps_pinned_guidance_before_validation() {
    use cma_conversation_service::managed_refresh::rules::{guidance, refresh_guidance};

    assert_eq!(refresh_guidance(None, "requested"), "requested");
    assert_eq!(refresh_guidance(Some(" pinned "), "requested"), " pinned ");
    let invalid = refresh_guidance(Some(""), "requested");
    assert_eq!(invalid, "");
    assert!(!guidance(None, invalid.as_bytes(), &[]));
}

#[test]
fn refresh_preserves_the_origin_of_its_readiness_receipt() {
    use cma_conversation_service::managed_refresh::rules::{refresh_source, RefreshSource};

    assert_eq!(refresh_source(None), RefreshSource::Context);
    assert_eq!(refresh_source(Some("")), RefreshSource::Transport(""));
    assert_eq!(refresh_source(Some("origin")), RefreshSource::Transport("origin"));
}

#[test]
fn managed_refresh_keeps_boundary_and_cooldown() {
    use cma_conversation_service::managed_refresh::rules::{
        guidance, refresh_cooldown, refresh_failure, refresh_pending,
    };
    use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery::{
        PreWriteFailed, RecoveryRequired,
    };

    assert!(guidance(None, b" ", &[]));
    assert!(!guidance(None, b"", &[]));
    assert!(!guidance(None, b"before\0after", &[]));
    assert!(guidance(None, "é".repeat(8192).as_bytes(), &[]));
    assert!(!guidance(None, "é".repeat(8193).as_bytes(), &[]));
    assert!(guidance(Some(1), b"guide", &vec!["old".into(); 8]));
    assert!(!guidance(Some(1), b"guide", &vec!["old".into(); 9]));
    assert!(!guidance(Some(1), b"guide", &["\0".into()]));
    assert!(!guidance(Some(0), b"guide", &[]));
    assert!(refresh_cooldown(Some((100, 99))));
    assert!(refresh_cooldown(Some((100, 129))));
    assert!(!refresh_cooldown(Some((100, 130))));
    assert!(!refresh_cooldown(None));
    assert!(!refresh_pending(8, 7));
    assert!(!refresh_pending(8, 8));
    assert!(refresh_pending(8, 9));
    assert!(!refresh_pending(u64::MAX, u64::MAX));
    assert!(refresh_failure(8, Some(8), PreWriteFailed));
    assert!(!refresh_failure(8, Some(7), PreWriteFailed));
    assert!(!refresh_failure(8, Some(8), RecoveryRequired));
    assert!(!refresh_failure(8, None, PreWriteFailed));
}
#[test]
fn managed_refresh_keeps_receipt_and_selected_origin() {
    use cma_conversation_service::managed_refresh::rules::{refresh_receipt, RefreshSource};

    assert_eq!(refresh_receipt(RefreshSource::Context, Some("context")), Some(("context", None)));
    assert_eq!(
        refresh_receipt(RefreshSource::Transport("caller origin"), Some("transport")),
        Some(("transport", Some("caller origin"))),
    );
    assert_eq!(refresh_receipt(RefreshSource::Transport("caller origin"), None::<&str>), None);
}
#[test]
fn managed_writer_refuses_a_changed_parent_or_operation() {
    use cma_conversation_service::managed_refresh::rules::{
        refresh_writer_operation, refresh_writer_parent,
    };
    use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery::{
        DispatchFenced, WriteConfirmed,
    };
    use cma_sandbox_domain::status::SandboxStatus::{Active, Paused};

    assert!(refresh_writer_parent("owner", "owner", Active, None::<&u64>));
    assert!(!refresh_writer_parent("owner", "other", Active, None::<&u64>));
    assert!(!refresh_writer_parent("owner", "owner", Paused, None::<&u64>));
    assert!(!refresh_writer_parent("owner", "owner", Active, Some(&19u64)));
    assert!(refresh_writer_operation(20, Some((20, DispatchFenced, true))));
    assert!(!refresh_writer_operation(20, Some((21, DispatchFenced, true))));
    assert!(!refresh_writer_operation(20, Some((20, WriteConfirmed, true))));
    assert!(!refresh_writer_operation(20, Some((20, DispatchFenced, false))));
    assert!(!refresh_writer_operation(20, None));
}
#[test]
fn replay_requires_the_complete_retained_context() {
    use cma_conversation_service::managed_refresh::rules::{
        refresh_replay_intent, refresh_replay_record, refresh_text_equal, RefreshReplayIntent,
        RefreshReplayRecord,
    };
    use cma_conversation_service::settings_replay::rules::SettingFields;
    use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery::RecoveryRequired;

    assert!(refresh_text_equal(None, None));
    assert!(!refresh_text_equal(Some(""), None));
    let record = RefreshReplayRecord {
        sequence: 3,
        generation: 7,
        turn: 9,
        delivery: RecoveryRequired,
        fenced_at: "fenced",
        confirmed_at: None,
        observed_at: None,
        failed_at: Some("failed"),
        failure: Some(("code", "detail", "failed")),
    };
    assert!(refresh_replay_record(record, record));
    assert!(!refresh_replay_record(record, RefreshReplayRecord { turn: 10, ..record }));
    assert!(!refresh_replay_record(
        record,
        RefreshReplayRecord { failure: Some(("code", "different detail", "failed")), ..record },
    ));
    let intent = RefreshReplayIntent {
        origin: Some("transport"),
        revision: 13,
        receipt: "receipt",
        guidance: "guide",
        prior_guidance: &["first".into(), "second".into()],
        settings: SettingFields { model: "model", effort: 0, permission: 0, prompt: None },
        working_directory: Some("/project"),
    };
    assert!(refresh_replay_intent(intent, intent));
    assert!(!refresh_replay_intent(
        intent,
        RefreshReplayIntent { prior_guidance: &["second".into(), "first".into()], ..intent },
    ));
    assert!(!refresh_replay_intent(intent, RefreshReplayIntent { working_directory: None, ..intent }));
    assert!(!refresh_replay_intent(intent, RefreshReplayIntent { receipt: "other", ..intent }));
    assert!(!refresh_replay_intent(intent, RefreshReplayIntent { origin: None, ..intent }));
}

#[test]
fn replay_needs_the_current_owner_and_settled_agent() {
    use cma_conversation_service::managed_refresh::rules::{
        refresh_replay_authorized, RefreshReplayActivity, RefreshReplayIntent, RefreshReplayRecord,
    };
    use cma_conversation_service::settings_replay::rules::SettingFields;
    use cma_sandbox_domain::{agent_operation_delivery::AgentOperationDelivery, status::AgentStatus};

    let record = RefreshReplayRecord {
        sequence: 3,
        generation: 6,
        turn: 3,
        delivery: AgentOperationDelivery::RecoveryRequired,
        fenced_at: "2026-01-01T00:00:00Z",
        confirmed_at: None,
        observed_at: None,
        failed_at: Some("2026-01-01T00:00:01Z"),
        failure: Some(("unavailable", "writer disconnected", "2026-01-01T00:00:01Z")),
    };
    let intent = RefreshReplayIntent {
        origin: None,
        revision: 2,
        receipt: "receipt",
        guidance: "guidance",
        prior_guidance: &[],
        settings: SettingFields { model: "model-a", effort: 0, permission: 0, prompt: None },
        working_directory: Some("workspace"),
    };
    let original = Some((record, intent));
    let ready = RefreshReplayActivity {
        owner_current: true,
        status: AgentStatus::Ready,
        stop_requested: false,
        work_settled: true,
        active_turn: None,
    };
    assert!(refresh_replay_authorized(ready, original, original));
    assert!(!refresh_replay_authorized(ready, original, None));
    let changed = RefreshReplayIntent { working_directory: None, ..intent };
    assert!(!refresh_replay_authorized(ready, original, Some((record, changed))));
    for activity in [
        RefreshReplayActivity { owner_current: false, ..ready },
        RefreshReplayActivity { status: AgentStatus::Working, ..ready },
        RefreshReplayActivity { stop_requested: true, ..ready },
        RefreshReplayActivity { work_settled: false, ..ready },
        RefreshReplayActivity { active_turn: Some(3), ..ready },
    ] {
        assert!(!refresh_replay_authorized(activity, original, original));
    }
}

#[test]
fn refresh_writer_preserves_the_retained_request_and_sequence() {
    use cma_conversation_service::managed_refresh::rules::{
        project_retained_refresh, refresh_write_request, RefreshRequest, RetainedRefresh,
    };

    let settings = (17, "model-a");
    let old = ["old prompt".to_owned()];
    let request = project_retained_refresh(RetainedRefresh::Context {
        origin: Some("observed origin"),
        receipt: "writer receipt",
        revision: 9,
        guidance: "new prompt",
        prior_guidance: &old,
        settings: &settings,
        working_directory: None,
    });
    let (sent, sequence) = refresh_write_request(request, 12).unwrap();
    assert_eq!(sequence, 12);
    assert_eq!(sent.revision, 9);
    assert_eq!(sent.origin, Some("observed origin"));
    assert_eq!(sent.receipt, "writer receipt");
    assert_eq!(sent.guidance, "new prompt");
    assert_eq!(sent.prior_guidance, &old);
    assert_eq!(*sent.settings, (17, "model-a"));
    assert_eq!(sent.working_directory, None);
    assert!(refresh_write_request(None::<RefreshRequest<'_, u8>>, 12).is_none());
    assert!(project_retained_refresh(RetainedRefresh::<u8>::Other).is_none());
}

#[test]
fn refresh_replay_retires_only_the_prewrite_identity_conflict() {
    use cma_conversation_service::managed_refresh::rules::{
        refresh_replay_reply, RefreshReplayDisposition, RefreshReplayReply,
    };

    assert_eq!(
        refresh_replay_reply(RefreshReplayReply::<String>::Confirmed),
        Ok(RefreshReplayDisposition::Confirm)
    );
    assert_eq!(
        refresh_replay_reply(RefreshReplayReply::<String>::IdentityChanged),
        Ok(RefreshReplayDisposition::Retire)
    );
    assert_eq!(
        refresh_replay_reply(RefreshReplayReply::Failed("uncertain write".to_owned())),
        Err("uncertain write".to_owned())
    );
}

#[test]
fn refresh_settlement_requires_the_retained_sequence() {
    use cma_conversation_service::managed_refresh::rules::refresh_replay_revision;

    assert_eq!(refresh_replay_revision(3, None), None);
    assert_eq!(refresh_replay_revision(3, Some((3, None))), None);
    assert_eq!(refresh_replay_revision(3, Some((4, Some(18)))), None);
    assert_eq!(refresh_replay_revision(3, Some((3, Some(18)))), Some(18));
}

#[test]
fn refresh_requires_new_idle_work_and_valid_settings() {
    use cma_conversation_service::managed_refresh::rules::{refresh_preflight, refresh_settings_ready};

    assert!(refresh_preflight(4, 5, true));
    assert!(!refresh_preflight(4, 4, true));
    assert!(!refresh_preflight(4, 3, true));
    assert!(!refresh_preflight(4, 5, false));
    assert!(!refresh_settings_ready(Err::<(), _>("model")));
    assert!(!refresh_settings_ready(Err::<Option<()>, _>("prompt")));
    assert!(refresh_settings_ready(Ok::<_, &str>(())));
    assert!(refresh_settings_ready(Ok::<Option<()>, &str>(None)));
}

#[test]
fn refresh_guard_preserves_custody() {
    use cma_conversation_service::managed_refresh::rules::{refresh_guard, RefreshGuardActivity};
    use cma_conversation_service::settings_replay::rules::RuntimeBinding;
    use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery::{DispatchFenced, WriteConfirmed};
    use cma_sandbox_domain::status::SandboxStatus::{Active, Paused};

    let expected = RuntimeBinding {
        agent: "agent-a",
        conversation: "conv-a",
        generation: 4,
    };
    let replay = RefreshGuardActivity::Replay { current: true };
    let lost_replay = RefreshGuardActivity::Replay { current: false };
    let dispatch = |idle, operation| RefreshGuardActivity::Dispatch {
        idle,
        sequence: 9,
        operation,
    };
    let owned = |activity, observed| {
        refresh_guard(activity, expected, observed, "owner", "owner", Active, None::<&u64>)
    };

    assert!(owned(replay, Some(expected)));
    assert!(!owned(lost_replay, Some(expected)));
    assert!(!owned(replay, None));
    assert!(!owned(replay, Some(RuntimeBinding { generation: 5, ..expected })));
    assert!(!owned(replay, Some(RuntimeBinding { agent: "agent-b", ..expected })));
    assert!(!owned(replay, Some(RuntimeBinding { conversation: "conv-b", ..expected })));
    assert!(!refresh_guard(replay, expected, Some(expected), "owner", "other", Active, None::<&u64>));
    assert!(!refresh_guard(replay, expected, Some(expected), "owner", "owner", Paused, None::<&u64>));
    assert!(!refresh_guard(replay, expected, Some(expected), "owner", "owner", Active, Some(&1u64)));

    assert!(owned(dispatch(true, Some((9, DispatchFenced, true))), Some(expected)));
    assert!(!owned(dispatch(false, Some((9, DispatchFenced, true))), Some(expected)));
    assert!(!owned(dispatch(true, Some((8, DispatchFenced, true))), Some(expected)));
    assert!(!owned(dispatch(true, Some((9, WriteConfirmed, true))), Some(expected)));
    assert!(!owned(dispatch(true, Some((9, DispatchFenced, false))), Some(expected)));
}
