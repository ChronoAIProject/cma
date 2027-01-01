use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use super::*;
use layer2_core::resource_access::*;
use layer2_core::sandbox::store::PageRequest;

#[path = "recovery_test_fixtures.rs"]
mod fixtures;

#[path = "command_record_names_tests.rs"]
mod command_record_names;

use fixtures::{
    caller_context, default_authority, mutate_share, submission, Harness, ReadHook, RefreshMutation,
};

#[tokio::test]
async fn only_unpinned_append_can_follow_output_in_the_same_authorized_turn() {
    let h = Harness::new("custody-1", None).await;
    let mut input = submission("followup");
    let (mut authorized, request) = h
        .service
        .prepare(
            &caller_context("owner", None),
            "selected-credential",
            CommandSubmissionSource::Api,
            input.clone(),
        )
        .await
        .unwrap();
    let observed = authorized.snapshot.lineage.agent.as_mut().unwrap();
    observed.status = layer2_core::sandbox::AgentStatus::Working;
    observed.conversation.active_turn = Some(1);
    let refresh = RevisionRefresh::capture(&authorized, &input, &request, None);
    let observed = refresh.retained_append(&authorized, &request).unwrap();
    let parent = &authorized.snapshot.lineage.sandbox;
    let mut next = observed.clone();
    next.revision += 3;
    next.conversation.last_seq += 3;
    assert_eq!(
        validate_command_reservation(&request, &next, parent),
        Err(CommandLedgerError::Conflict)
    );
    request
        .validate_retained_append(observed, &next, parent)
        .unwrap();
    input.expected_agent_revision = Some(observed.revision);
    assert!(
        RevisionRefresh::capture(&authorized, &input, &request, None)
            .retained_append(&authorized, &request)
            .is_none()
    );
    let mut ordered = request.clone();
    let AgentCommand::Message { order, .. } = &mut ordered.envelope.command else {
        unreachable!()
    };
    *order = AgentInputOrder::AfterLatestTurn { turn_sequence: 1 };
    assert!(refresh.retained_append(&authorized, &ordered).is_none());
    assert_eq!(
        ordered.validate_retained_append(observed, &next, parent),
        Err(CommandLedgerError::Conflict)
    );
    let changes: [fn(&mut layer2_core::sandbox::Agent); 7] = [
        |agent| agent.conversation.active_turn = Some(2),
        |agent| agent.conversation.active_turn = None,
        |agent| agent.conversation.runtime_generation = Some(4),
        |agent| agent.conversation.conversation_id = Some("replacement".into()),
        |agent| agent.worktree_id = layer2_core::WorktreeId("replacement".into()),
        |agent| agent.conversation.last_seq = 1,
        |agent| agent.work.next_fence += 1,
    ];
    for change in changes {
        let mut changed = next.clone();
        change(&mut changed);
        assert_eq!(
            request.validate_retained_append(observed, &changed, parent),
            Err(CommandLedgerError::Conflict)
        );
    }
    assert_eq!(h.authority.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn known_aborted_refresh_target_mismatch_recovers_terminal_receipt() {
    for mutation in [
        RefreshMutation::StopAgent,
        RefreshMutation::ActiveTurnChange,
    ] {
        let h = Harness::new("custody-1", None).await;
        let owner = caller_context("owner", None);
        let terminal = h
            .admit_and_reject_terminal(&owner, CommandSubmissionSource::Api, "target-drift")
            .await;
        h.reset_counters();
        h.command_store.arm_known_aborted(mutation);

        let recovered = h
            .service
            .admit(
                &owner,
                "selected-credential",
                CommandSubmissionSource::Api,
                submission("target-drift"),
            )
            .await
            .unwrap();
        assert_eq!(recovered, terminal);
        assert_eq!(recovered.status, AgentResponseStatus::Failed);
        assert_eq!(
            recovered.failure,
            Some(CommandFailureCode::AuthorityRevoked)
        );
        assert_eq!(h.authority.calls.load(Ordering::SeqCst), 2);
    }
}

#[tokio::test]
async fn known_aborted_refresh_policy_drift_recovers_terminal_receipt() {
    let h = Harness::new("custody-1", None).await;
    let owner = caller_context("owner", None);
    let terminal = h
        .admit_and_reject_terminal(&owner, CommandSubmissionSource::Api, "policy-drift")
        .await;
    h.reset_counters();
    h.command_store
        .arm_known_aborted(RefreshMutation::PolicyDrift);

    let recovered = h
        .service
        .admit(
            &owner,
            "selected-credential",
            CommandSubmissionSource::Api,
            submission("policy-drift"),
        )
        .await
        .unwrap();
    assert_eq!(recovered, terminal);
    assert_eq!(h.authority.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn known_aborted_refresh_same_scope_authorization_drift_recovers_terminal_receipt() {
    let h = Harness::new("grant-1", Some("principal-a")).await;
    let owner = caller_context("owner", None);
    let terminal = h
        .admit_and_reject_terminal(&owner, CommandSubmissionSource::Api, "rotated-grant")
        .await;
    h.reset_counters();
    h.authority
        .set_refresh(Ok(default_authority("grant-2", Some("principal-a"))));
    h.command_store.arm_known_aborted(RefreshMutation::None);

    let recovered = h
        .service
        .admit(
            &owner,
            "selected-credential",
            CommandSubmissionSource::Api,
            submission("rotated-grant"),
        )
        .await
        .unwrap();
    assert_eq!(recovered, terminal);
    assert_eq!(h.authority.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn known_aborted_refresh_changed_scope_fails_closed_even_with_terminal_receipt() {
    let h = Harness::new("custody-1", None).await;
    let owner = caller_context("owner", None);
    let _terminal = h
        .admit_and_reject_terminal(&owner, CommandSubmissionSource::Api, "changed-scope")
        .await;
    h.reset_counters();
    h.authority
        .set_refresh(Ok(default_authority("replacement-custody", None)));
    h.command_store.arm_known_aborted(RefreshMutation::None);

    assert!(matches!(
        h.service
            .admit(
                &owner,
                "selected-credential",
                CommandSubmissionSource::Api,
                submission("changed-scope"),
            )
            .await,
        Err(CommandAdmissionError::Ledger(CommandLedgerError::Conflict))
    ));
    assert_eq!(h.command_store.read_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn known_aborted_refresh_mismatch_without_receipt_or_with_non_terminal_fails_closed() {
    let h = Harness::new("custody-1", None).await;
    let owner = caller_context("owner", None);

    h.command_store
        .arm_known_aborted(RefreshMutation::PolicyDrift);
    assert!(matches!(
        h.service
            .admit(
                &owner,
                "selected-credential",
                CommandSubmissionSource::Api,
                submission("absent-key"),
            )
            .await,
        Err(CommandAdmissionError::Ledger(CommandLedgerError::Conflict))
    ));
    assert!(h
        .store
        .command_work_rows(&PageRequest::default())
        .await
        .unwrap()
        .is_empty());

    let queued = h
        .service
        .admit(
            &owner,
            "selected-credential",
            CommandSubmissionSource::Api,
            submission("queued-key"),
        )
        .await
        .unwrap();
    assert_eq!(queued.status, AgentResponseStatus::Queued);
    h.command_store
        .arm_known_aborted(RefreshMutation::ActiveTurnChange);
    assert!(matches!(
        h.service
            .admit(
                &owner,
                "selected-credential",
                CommandSubmissionSource::Api,
                submission("queued-key"),
            )
            .await,
        Err(CommandAdmissionError::Ledger(CommandLedgerError::Conflict))
    ));
}

#[tokio::test]
async fn known_aborted_refresh_mismatch_with_changed_payload_returns_idempotency_conflict() {
    let h = Harness::new("custody-1", None).await;
    let owner = caller_context("owner", None);
    let _terminal = h
        .admit_and_reject_terminal(&owner, CommandSubmissionSource::Api, "payload-key")
        .await;
    let mut changed = submission("payload-key");
    changed.command = AgentCommand::message("different input");
    h.command_store
        .arm_known_aborted(RefreshMutation::StopAgent);
    assert!(matches!(
        h.service
            .admit(
                &owner,
                "selected-credential",
                CommandSubmissionSource::Api,
                changed,
            )
            .await,
        Err(CommandAdmissionError::Ledger(
            CommandLedgerError::IdempotencyConflict
        ))
    ));
}

#[tokio::test]
async fn known_aborted_revoked_deferred_authority_never_leaks_terminal_receipt() {
    for expected_error in [
        CommandAuthorizationError::Revoked,
        CommandAuthorizationError::RenewalRequired,
    ] {
        let h = Harness::new("custody-1", None).await;
        let owner = caller_context("owner", None);
        let _terminal = h
            .admit_and_reject_terminal(&owner, CommandSubmissionSource::Api, "revoked-auth")
            .await;
        h.reset_counters();
        h.authority.set_refresh(Err(expected_error.clone()));
        h.command_store.arm_known_aborted(RefreshMutation::None);

        assert!(matches!(
            h.service
                .admit(
                    &owner,
                    "selected-credential",
                    CommandSubmissionSource::Api,
                    submission("revoked-auth"),
                )
                .await,
            Err(CommandAdmissionError::Authority(error)) if error == expected_error
        ));
        assert_eq!(h.command_store.read_calls.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn known_aborted_revoked_resource_share_never_leaks_terminal_receipt() {
    let h = Harness::new("member-custody", None).await;
    let grant = mutate_share(&h.store, "grant-member", ShareMode::OrgRoles, None).await;
    let member = caller_context("member", None);
    let _terminal = h
        .admit_and_reject_terminal(&member, CommandSubmissionSource::Api, "revoked-share")
        .await;
    h.reset_counters();
    h.command_store
        .arm_known_aborted(RefreshMutation::RevokeShare(Box::new(grant)));
    assert!(matches!(
        h.service
            .admit(
                &member,
                "selected-credential",
                CommandSubmissionSource::Api,
                submission("revoked-share"),
            )
            .await,
        Err(CommandAdmissionError::Access(ResourceAccessError::Access(
            _
        )))
    ));
    assert_eq!(h.command_store.read_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn known_aborted_fence_drift_during_recovery_read_fails_closed() {
    let h = Harness::new("custody-1", None).await;
    let owner = caller_context("owner", None);
    let _terminal = h
        .admit_and_reject_terminal(&owner, CommandSubmissionSource::Api, "fence-failure")
        .await;
    h.command_store
        .arm_known_aborted(RefreshMutation::StopAgent);
    h.command_store.arm_read_hook(ReadHook::MutatePolicy);
    assert!(matches!(
        h.service
            .admit(
                &owner,
                "selected-credential",
                CommandSubmissionSource::Api,
                submission("fence-failure"),
            )
            .await,
        Err(CommandAdmissionError::Access(ResourceAccessError::Store(
            ResourceAccessStoreError::Conflict
        )))
    ));
}

#[tokio::test(start_paused = true)]
async fn known_aborted_expired_authority_before_refresh_fails_closed() {
    let h = Harness::new("custody-1", None).await;
    let owner = caller_context("owner", Some(SystemTime::now() + Duration::from_secs(5)));
    let _terminal = h
        .admit_and_reject_terminal(&owner, CommandSubmissionSource::Api, "expired-deadline")
        .await;
    h.reset_counters();
    h.command_store
        .arm_known_aborted(RefreshMutation::Sleep(Duration::from_secs(6)));
    assert!(matches!(
        h.service
            .admit(
                &owner,
                "selected-credential",
                CommandSubmissionSource::Api,
                submission("expired-deadline"),
            )
            .await,
        Err(CommandAdmissionError::Ledger(CommandLedgerError::Conflict))
    ));
    assert_eq!(h.command_store.read_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn known_aborted_expired_authority_during_recovery_read_fails_closed() {
    let h = Harness::new("custody-1", None).await;
    let owner = caller_context("owner", Some(SystemTime::now() + Duration::from_secs(5)));
    let _terminal = h
        .admit_and_reject_terminal(&owner, CommandSubmissionSource::Api, "expire-during-read")
        .await;
    h.reset_counters();
    h.command_store
        .arm_known_aborted(RefreshMutation::StopAgent);
    h.command_store
        .arm_read_hook(ReadHook::Sleep(Duration::from_secs(6)));
    let started = tokio::time::Instant::now();
    assert!(matches!(
        h.service
            .admit(
                &owner,
                "selected-credential",
                CommandSubmissionSource::Api,
                submission("expire-during-read"),
            )
            .await,
        Err(CommandAdmissionError::Ledger(CommandLedgerError::Conflict))
    ));
    assert!(started.elapsed() <= Duration::from_secs(5));
}

#[tokio::test(start_paused = true)]
async fn known_aborted_slow_recovery_read_cannot_extend_io_budget() {
    let h = Harness::new("custody-1", None).await;
    let owner = caller_context("owner", None);
    let _terminal = h
        .admit_and_reject_terminal(&owner, CommandSubmissionSource::Api, "slow-read")
        .await;
    h.command_store
        .arm_known_aborted(RefreshMutation::StopAgent);
    h.command_store
        .arm_read_hook(ReadHook::Sleep(IO_BOUND + Duration::from_secs(2)));
    let started = tokio::time::Instant::now();
    assert!(matches!(
        h.service
            .admit(
                &owner,
                "selected-credential",
                CommandSubmissionSource::Api,
                submission("slow-read"),
            )
            .await,
        Err(CommandAdmissionError::Ledger(CommandLedgerError::Conflict))
    ));
    assert!(started.elapsed() <= IO_BOUND);
}

#[tokio::test]
async fn known_aborted_refresh_mismatch_with_user_interface_source_fails_closed() {
    let h = Harness::new("custody-1", None).await;
    let owner = caller_context("owner", None);
    let _terminal = h
        .admit_and_reject_terminal(&owner, CommandSubmissionSource::UserInterface, "ui-source")
        .await;
    h.reset_counters();
    h.command_store
        .arm_known_aborted(RefreshMutation::StopAgent);
    assert!(matches!(
        h.service
            .admit(
                &owner,
                "selected-credential",
                CommandSubmissionSource::UserInterface,
                submission("ui-source"),
            )
            .await,
        Err(CommandAdmissionError::Ledger(CommandLedgerError::Conflict))
    ));
    assert_eq!(h.command_store.read_calls.load(Ordering::SeqCst), 0);
}
