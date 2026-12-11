use std::sync::Arc;

use super::*;
use crate::sandbox::{
    financial_admission::{
        test_support::{restricted, ScriptedStanding},
        FinancialAdmissionError, SpendingAction,
    },
    AgentOperationError,
};
use crate::SubjectId;

const SYNTHETIC_CUSTODY: &str = "synthetic-custody";

fn assert_financial_error(
    result: Result<CommandStatusView, CommandAdmissionError>,
    expected: &FinancialAdmissionError,
) {
    assert!(
        matches!(&result, Err(CommandAdmissionError::Input(AgentOperationError::Financial(error)))
            if error == expected),
        "expected {expected:?}, got {result:?}"
    );
}

#[tokio::test]
async fn paid_command_requires_standing_before_reserving_and_replays_after_commit() {
    for refusal in [restricted(), FinancialAdmissionError::Unavailable] {
        let h = Harness::new(SYNTHETIC_CUSTODY, None).await;
        let caller = caller_context("owner", None);
        let request = submission("synthetic-standing-initial");
        let standing = Arc::new(ScriptedStanding::new([Err(refusal.clone()), Ok(())]));
        let service = h.service.with_financial_admission(Some(standing.clone()));

        assert_financial_error(
            service
                .admit(
                    &caller,
                    SYNTHETIC_CUSTODY,
                    CommandSubmissionSource::Api,
                    request.clone(),
                )
                .await,
            &refusal,
        );
        assert_eq!(h.command_store.reserve_calls.load(Ordering::SeqCst), 0);
        assert!(service
            .lookup_admitted(
                &caller,
                SYNTHETIC_CUSTODY,
                CommandSubmissionSource::Api,
                request.clone()
            )
            .await
            .unwrap()
            .is_none());

        let accepted = service
            .admit(
                &caller,
                SYNTHETIC_CUSTODY,
                CommandSubmissionSource::Api,
                request.clone(),
            )
            .await
            .unwrap();
        assert_eq!(accepted.status, AgentResponseStatus::Queued);
        let replayed = service
            .admit(
                &caller,
                SYNTHETIC_CUSTODY,
                CommandSubmissionSource::Api,
                request,
            )
            .await
            .unwrap();
        assert_eq!(replayed, accepted);
        assert_eq!(h.command_store.reserve_calls.load(Ordering::SeqCst), 1);
        standing.assert_calls(&[
            (SubjectId::new("owner"), SpendingAction::ContinueCompute),
            (SubjectId::new("owner"), SpendingAction::ContinueCompute),
        ]);
    }
}

#[tokio::test]
async fn paid_command_rechecks_standing_after_known_aborted_reservation() {
    let h = Harness::new(SYNTHETIC_CUSTODY, None).await;
    let caller = caller_context("owner", None);
    let request = submission("synthetic-standing-after-abort");
    let refusal = restricted();
    let standing = Arc::new(ScriptedStanding::new([Ok(()), Err(refusal.clone())]));
    let service = h.service.with_financial_admission(Some(standing.clone()));
    h.command_store.arm_known_aborted(RefreshMutation::None);

    assert_financial_error(
        service
            .admit(
                &caller,
                SYNTHETIC_CUSTODY,
                CommandSubmissionSource::Api,
                request.clone(),
            )
            .await,
        &refusal,
    );
    assert_eq!(h.authority.calls.load(Ordering::SeqCst), 2);
    assert_eq!(h.command_store.reserve_calls.load(Ordering::SeqCst), 1);
    standing.assert_calls(&[
        (SubjectId::new("owner"), SpendingAction::ContinueCompute),
        (SubjectId::new("owner"), SpendingAction::ContinueCompute),
    ]);
    assert!(service
        .lookup_admitted(
            &caller,
            SYNTHETIC_CUSTODY,
            CommandSubmissionSource::Api,
            request
        )
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn delegated_paid_command_checks_the_stored_sandbox_owner_standing() {
    let h = Harness::new(SYNTHETIC_CUSTODY, None).await;
    mutate_share(
        &h.store,
        "synthetic-steady-share",
        ShareMode::OrgRoles,
        None,
    )
    .await;
    let delegate = caller_context("member", None);
    let refusal = restricted();
    let standing = Arc::new(ScriptedStanding::new([Err(refusal.clone())]));
    let service = h.service.with_financial_admission(Some(standing.clone()));
    assert_financial_error(
        service
            .admit(
                &delegate,
                SYNTHETIC_CUSTODY,
                CommandSubmissionSource::Api,
                submission("synthetic-delegated-spend"),
            )
            .await,
        &refusal,
    );
    assert_eq!(h.command_store.reserve_calls.load(Ordering::SeqCst), 0);
    standing.assert_calls(&[(SubjectId::new("owner"), SpendingAction::ContinueCompute)]);
}
