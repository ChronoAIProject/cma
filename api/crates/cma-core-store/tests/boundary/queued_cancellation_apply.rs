use cma_core_store::queued_cancellation_apply::{
    binding, fence_stale_source, revive_receipt_filter,
    rules::{withdrawal_observation, StaleSourceWrite, WithdrawalObservation},
};
use layer2_core::sandbox::agent_io::CommandLedgerError;
use mongodb::bson::{doc, Bson};

#[test]
fn only_retained_active_turn_rechecks_the_previous_revision() {
    use WithdrawalObservation::{CheckPrior, Current, Stale};

    assert_eq!(
        withdrawal_observation(false, true, true, 8, 9),
        CheckPrior(8)
    );
    assert_eq!(withdrawal_observation(false, false, true, 8, 9), Stale);
    assert_eq!(withdrawal_observation(false, true, false, 8, 9), Stale);
    assert_eq!(withdrawal_observation(false, true, true, 8, 10), Stale);
    assert_eq!(
        withdrawal_observation(false, true, true, u64::MAX, 0),
        Stale
    );
    assert_eq!(withdrawal_observation(true, true, true, 8, 9), Current);
}

#[test]
fn revive_receipt_filter_preserves_signed_source_coordinates() {
    let filter = revive_receipt_filter("agent", "source", 19, 8).unwrap();
    assert_eq!(
        filter,
        doc! {
            "agent_id": "agent",
            "status": "completed",
            "agent_order": {"$gt": Bson::Int64(19)},
            "queued_cancellation.target.source_command_id": "source",
            "queued_cancellation.target.expected_command_revision": Bson::Int64(7),
        }
    );
    assert_eq!(
        filter.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "agent_id",
            "status",
            "agent_order",
            "queued_cancellation.target.source_command_id",
            "queued_cancellation.target.expected_command_revision",
        ]
    );
    let maximum = i64::MAX as u64;
    let edge = revive_receipt_filter("agent", "source", maximum, maximum + 1).unwrap();
    assert_eq!(
        edge.get_document("agent_order")
            .unwrap()
            .get_i64("$gt")
            .unwrap(),
        i64::MAX
    );
    assert_eq!(
        edge.get_i64("queued_cancellation.target.expected_command_revision")
            .unwrap(),
        i64::MAX
    );
    for (order, revision) in [(19, 0), (maximum + 1, 8), (19, maximum + 2)] {
        assert!(matches!(
            revive_receipt_filter("agent", "source", order, revision),
            Err(CommandLedgerError::Corrupt)
        ));
    }
}

#[test]
fn missing_cancellation_sidecar_differs_from_corrupt_bson() {
    assert!(binding(&doc! {}).unwrap().is_none());
    assert!(matches!(
        binding(&doc! {"queued_cancellation": Bson::Null}),
        Err(CommandLedgerError::Corrupt)
    ));
}

#[tokio::test]
async fn source_confirmation_precedes_resource_fences() {
    use StaleSourceWrite::{Resources, Source};

    let mut calls = Vec::new();
    fence_stale_source(&mut calls, |calls, write| async move {
        calls.push(write);
        Ok::<_, &str>(calls)
    })
    .await
    .unwrap();
    assert_eq!(calls, [Source, Resources]);

    let mut calls = Vec::new();
    let refusal = fence_stale_source(&mut calls, |calls, write| async move {
        calls.push(write);
        Err("source fence refused")
    })
    .await;
    assert_eq!(refusal, Err("source fence refused"));
    assert_eq!(calls, [Source]);
}
