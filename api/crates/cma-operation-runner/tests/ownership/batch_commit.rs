use cma_operation_runner::agent_ownership::{
    batch_commit::{
        batch_renewal_final, batch_renewal_warning, resolve_batch_commit, settle_batch_commit,
        BatchCommit, BatchCommitUnconfirmed, BatchRenewalFinal,
    },
    batch_write::RenewalBatchReceipt,
    renewal_diagnostics::RenewalDiagnostic,
    store, OwnershipError, OwnershipToken, PROTOCOL_VERSION,
};
use cma_kit_mongo::transactions::CommitResolution;
use cma_types::AgentId;
use mongodb::error::Error;
use std::cell::Cell;

#[test]
fn readback_retains_the_relevant_error() {
    assert_eq!(settle_batch_commit::<u8, u16>(31, Ok(false)), Ok(Some(31)));
    assert_eq!(settle_batch_commit::<u8, u16>(31, Ok(true)), Ok(None));
    assert_eq!(settle_batch_commit(31u8, Err(7u16)), Err(7));
}

#[test]
fn batch_diagnostics_distinguish_timeout_store_failure_and_success() {
    assert_eq!(batch_renewal_warning(Err(())), Some("transaction_deadline"));
    assert_eq!(
        batch_renewal_warning(Ok(Some(&OwnershipError::Unavailable("store".into())))),
        Some("store_unavailable")
    );
    assert_eq!(
        batch_renewal_warning(Ok(Some(&OwnershipError::Stale))),
        None
    );
    assert_eq!(batch_renewal_warning(Ok(None)), None);
    assert!(matches!(batch_renewal_final::<u8>(Err(())), BatchRenewalFinal::TimedOut));
    assert!(matches!(
        batch_renewal_final::<u8>(Ok(Err(OwnershipError::IncompatibleProtocol))),
        BatchRenewalFinal::Rejected(OwnershipError::IncompatibleProtocol),
    ));
    assert!(matches!(
        batch_renewal_final::<u8>(Ok(Ok(RenewalBatchReceipt::PartialMatchAborted))),
        BatchRenewalFinal::PartialMatchAborted,
    ));
    assert!(matches!(
        batch_renewal_final(Ok(Ok(RenewalBatchReceipt::Committed([3, 7])))),
        BatchRenewalFinal::Confirmed([3, 7]),
    ));
}

#[tokio::test]
async fn batch_commit_reads_back_only_uncertain_results() {
    let token = OwnershipToken {
        agent_id: AgentId("agent".into()),
        instance_id: "member".into(),
        protocol: PROTOCOL_VERSION,
        epoch: 7,
    };
    let mut diagnostic = RenewalDiagnostic::new(&token);
    let calls = Cell::new(0);
    let readback = || async {
        calls.set(calls.get() + 1);
        Ok(true)
    };

    assert!(matches!(
        resolve_batch_commit(Ok(BatchCommit::Committed), &mut diagnostic, readback)
            .await
            .unwrap(),
        BatchCommit::Committed
    ));
    let retry = Error::custom("confirmed abort");
    let outcome = resolve_batch_commit(Ok(BatchCommit::Retry(retry)), &mut diagnostic, readback)
        .await
        .unwrap();
    let BatchCommit::Retry(error) = outcome else {
        panic!("an acknowledged abort must preserve its retry");
    };
    assert_eq!(error.get_custom::<&str>(), Some(&"confirmed abort"));

    let failed = Error::custom("definitive failure");
    let expected_failure = OwnershipError::Unavailable(failed.to_string());
    assert_eq!(
        resolve_batch_commit(
            Err(BatchCommitUnconfirmed::Failed(failed)),
            &mut diagnostic,
            readback,
        )
        .await
        .unwrap_err(),
        expected_failure,
    );
    assert_eq!(calls.get(), 0);

    let unknown = Error::custom("uncertain commit");
    assert!(matches!(
        resolve_batch_commit(
            Err(BatchCommitUnconfirmed::Unknown(unknown.clone())),
            &mut diagnostic,
            readback,
        )
        .await
        .unwrap(),
        BatchCommit::Committed
    ));
    assert_eq!(calls.get(), 1);

    let original_error = OwnershipError::Unavailable(unknown.to_string());
    assert_eq!(
        resolve_batch_commit(
            Err(BatchCommitUnconfirmed::Unknown(unknown.clone())),
            &mut diagnostic,
            || async { Ok(false) },
        )
        .await
        .unwrap_err(),
        original_error,
    );
    assert_eq!(
        resolve_batch_commit(
            Err(BatchCommitUnconfirmed::Unknown(unknown)),
            &mut diagnostic,
            || async { Err(OwnershipError::Stale) },
        )
        .await
        .unwrap_err(),
        OwnershipError::Stale,
    );
}

#[tokio::test]
async fn each_driver_result_keeps_its_error_and_only_an_unknown_one_is_read_back() {
    let token = OwnershipToken {
        agent_id: AgentId("agent".into()),
        instance_id: "member".into(),
        protocol: PROTOCOL_VERSION,
        epoch: 7,
    };
    let mut diagnostic = RenewalDiagnostic::new(&token);
    let calls = Cell::new(0);
    let readback = || async {
        calls.set(calls.get() + 1);
        Ok(true)
    };

    let committed = CommitResolution::Committed;
    assert!(matches!(
        store::resolve_batch_commit(committed, &mut diagnostic, readback).await,
        Ok(BatchCommit::Committed)
    ));
    let retry = CommitResolution::Retry(Error::custom("confirmed abort"));
    let Ok(BatchCommit::Retry(error)) =
        store::resolve_batch_commit(retry, &mut diagnostic, readback).await
    else {
        panic!("an acknowledged abort must preserve its retry");
    };
    assert_eq!(error.get_custom::<&str>(), Some(&"confirmed abort"));
    let failed = Error::custom("definitive failure");
    let expected = OwnershipError::Unavailable(failed.to_string());
    assert_eq!(
        store::resolve_batch_commit(CommitResolution::Failed(failed), &mut diagnostic, readback)
            .await
            .unwrap_err(),
        expected,
    );
    assert_eq!(calls.get(), 0);

    let unknown = Error::custom("uncertain commit");
    assert!(matches!(
        store::resolve_batch_commit(
            CommitResolution::Unknown(unknown.clone()),
            &mut diagnostic,
            readback,
        )
        .await,
        Ok(BatchCommit::Committed)
    ));
    assert_eq!(calls.get(), 1);
    let expected = OwnershipError::Unavailable(unknown.to_string());
    assert_eq!(
        store::resolve_batch_commit(
            CommitResolution::Unknown(unknown),
            &mut diagnostic,
            || async { Ok(false) },
        )
        .await
        .unwrap_err(),
        expected,
    );
}
