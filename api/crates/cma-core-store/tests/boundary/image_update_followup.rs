use super::retained_decisions::sandbox;
use super::retained_revive_readback::unreachable_store;
use cma_core_store::sandbox_storage::operation_readback::OperationCommitReadback;
use cma_core_store::sandbox_transactions::image_update_followup::{
    observe_staged, stored_owner_epoch, FollowupAdmission, ImageUpdateFollowupStore, StagedFollowup,
};
use cma_core_store::sandbox_transactions::image_update_followup_rules::{
    followup_aborts, followup_may_attempt, followup_member_named, followup_next,
    followup_owner_epoch, followup_target, FollowupNext, FollowupResult, StoredOwnerEpoch,
};
use cma_core_store::sandbox_transactions::ApplyError;
use futures_util::future::BoxFuture;
use layer2_core::budget::BudgetError;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxLifecycleBlocker, SandboxStatus};
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::error::{Error, ErrorKind, WriteFailure};
use mongodb::ClientSession;

/// A continuation that never read its Sandbox reaches none of these steps.
struct NoContinuation;

impl OperationCommitReadback for NoContinuation {
    fn read_operation_commit<'a>(
        &'a self,
        _session: &'a ClientSession,
        _predicate: Document,
        _error: Error,
    ) -> BoxFuture<'a, Result<Document, SandboxStoreError>> {
        panic!("no commit was sent")
    }
}

impl ImageUpdateFollowupStore for NoContinuation {
    fn decode_sandbox(&self, _row: &Document) -> Result<Sandbox, SandboxStoreError> {
        panic!("no Sandbox row was read")
    }

    fn server_time_ms(&self) -> BoxFuture<'_, Result<i64, SandboxStoreError>> {
        panic!("no target was pending")
    }

    fn stage_followup<'a>(
        &'a self,
        _session: &'a mut ClientSession,
        _expected: &'a Sandbox,
        _admission: FollowupAdmission<'a>,
    ) -> BoxFuture<'a, mongodb::error::Result<StagedFollowup>> {
        panic!("no target was pending")
    }

    fn wake_admission(&self) {
        panic!("no update was admitted")
    }
}

#[tokio::test]
async fn an_unread_sandbox_is_not_continued() {
    let store = unreachable_store().await;
    let id = sandbox().id;
    assert!(matches!(
        store
            .continue_image_update_followup(&NoContinuation, &id, "")
            .await,
        Err(SandboxStoreError::InvalidTransaction(
            "image update follow-up requires an owning member"
        ))
    ));
    assert!(matches!(
        store
            .continue_image_update_followup(&NoContinuation, &id, "member")
            .await,
        Err(SandboxStoreError::Unavailable(_))
    ));
}

#[test]
fn a_continuation_needs_an_owner_and_a_target() {
    assert!(followup_member_named("member"));
    assert!(!followup_member_named(""));
    for status in [
        SandboxStatus::Active,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Retiring,
        SandboxStatus::Failed,
    ] {
        assert_eq!(
            followup_target(status, Some("image")),
            (status == SandboxStatus::Active).then_some("image"),
            "{status:?}"
        );
        assert_eq!(followup_target(status, None), None);
    }
}

#[test]
fn a_stored_epoch_keeps_its_type_and_sign() {
    for (stored, observed, epoch) in [
        (None, StoredOwnerEpoch::Missing, Some(1)),
        (Some(Bson::Int32(1)), StoredOwnerEpoch::Signed(1), Some(1)),
        (
            Some(Bson::Int64(i64::MAX)),
            StoredOwnerEpoch::Signed(i64::MAX),
            Some(i64::MAX as u64),
        ),
        (Some(Bson::Int32(0)), StoredOwnerEpoch::Signed(0), None),
        (Some(Bson::Int64(-1)), StoredOwnerEpoch::Signed(-1), None),
        (Some(Bson::Null), StoredOwnerEpoch::Other, None),
        (Some(Bson::Double(1.0)), StoredOwnerEpoch::Other, None),
    ] {
        let mut row = Document::new();
        if let Some(stored) = stored {
            row.insert("owner_epoch", stored);
        }
        assert_eq!(stored_owner_epoch(&row), observed);
        assert_eq!(followup_owner_epoch(observed), epoch);
    }
}

#[test]
fn a_transient_failure_starts_three_attempts() {
    assert_eq!((0..9).filter(|n| followup_may_attempt(*n)).count(), 3);
    assert!(!followup_may_attempt(usize::MAX));
}

pub(super) fn driver_error(labels: &[&str]) -> Error {
    let concern = bson::deserialize_from_document(doc! {
        "code": 112, "codeName": "Synthetic", "errmsg": "fixture", "errorLabels": labels,
    })
    .unwrap();
    Error::from(ErrorKind::Write(WriteFailure::WriteConcernError(concern)))
}

#[test]
fn a_staged_result_keeps_its_original_error() {
    let transient = || driver_error(&["TransientTransactionError"]);
    let lost = || driver_error(&[]);
    let blocked = SandboxStoreError::LifecycleBusy {
        status: SandboxStatus::Active,
        reason: SandboxLifecycleBlocker::WorkInProgress,
    };
    let domain = |error| Ok(Err(ApplyError::Domain(error)));
    let driver = |error| Ok(Err(ApplyError::Driver(error)));
    // Staging result, continuation, abort of the started transaction
    for (staged, next, aborts) in [
        (Err(transient()), FollowupNext::Retry, false),
        (Err(lost()), FollowupNext::Refuse, false),
        (driver(transient()), FollowupNext::Retry, true),
        (driver(lost()), FollowupNext::Refuse, true),
        (
            domain(SandboxStoreError::Conflict),
            FollowupNext::Defer,
            true,
        ),
        (domain(blocked), FollowupNext::Defer, true),
        (
            domain(SandboxStoreError::Budget(BudgetError::OwnerExhausted)),
            FollowupNext::Defer,
            true,
        ),
        (
            domain(SandboxStoreError::Corrupt("row".into())),
            FollowupNext::Refuse,
            true,
        ),
        (Ok(Ok(None)), FollowupNext::NotPending, true),
        (Ok(Ok(Some(staged_update()))), FollowupNext::Commit, false),
    ] {
        let expected = match &staged {
            Err(error) | Ok(Err(ApplyError::Driver(error))) => Some(error.to_string()),
            Ok(Err(ApplyError::Domain(error))) => Some(error.to_string()),
            Ok(Ok(_)) => None,
        };
        let (result, kept) = observe_staged(staged);
        assert_eq!(followup_next(result), next, "{result:?}");
        assert_eq!(followup_aborts(result), aborts, "{result:?}");
        assert_eq!(kept.is_err(), expected.is_some());
        if let (Err(kept), Some(expected)) = (kept, expected) {
            assert!(kept.to_string().contains(&expected), "{kept}: {expected}");
        }
    }
    for (result, next) in [
        (FollowupResult::Committed, FollowupNext::Complete),
        (FollowupResult::CommitAborted, FollowupNext::Retry),
        (FollowupResult::CommitUnknown, FollowupNext::Confirm),
        (FollowupResult::CommitUnresolved, FollowupNext::Refuse),
    ] {
        assert_eq!(followup_next(result), next);
        assert!(!followup_aborts(result));
    }
}

fn staged_update() -> (Sandbox, ActiveOpLease) {
    let lease = ActiveOpLease::successor(
        None,
        "op-8".into(),
        MajorOpKind::UpdateSandboxImage,
        "member".into(),
        0,
    )
    .unwrap();
    (sandbox(), lease)
}
