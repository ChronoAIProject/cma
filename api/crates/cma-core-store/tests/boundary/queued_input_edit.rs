use cma_core_store::queued_input_edit::{apply_receipt, rules::*};

#[test]
fn replay_requires_the_exact_retained_fingerprint() {
    assert!(same_fingerprint(
        ExpectedFingerprint("exact"),
        RetainedFingerprint("exact")
    ));
    assert!(!same_fingerprint(
        ExpectedFingerprint("exact"),
        RetainedFingerprint("different")
    ));
}

#[test]
fn stale_observation_precedes_a_retained_receipt() {
    assert_eq!(observe(None::<u64>, Some(17)), Observation::Stale);
    assert_eq!(observe(Some(19), Some(17)), Observation::Replay(19, 17));
    assert_eq!(observe::<_, u64>(Some(19), None), Observation::Fresh(19));
}

#[test]
fn source_advance_requires_a_strictly_later_revision() {
    assert!(!source_advanced(7, 6));
    assert!(!source_advanced(7, 7));
    assert!(source_advanced(7, 8));
}

#[test]
fn lane_covers_orders_through_its_last_entry() {
    assert!(lane_contains(7, 6));
    assert!(lane_contains(7, 7));
    assert!(!lane_contains(7, 8));
}

#[test]
fn allocates_exactly_one_signed_lane_order() {
    assert_eq!(next_order(7), Some(8));
    assert_eq!(next_order(i64::MAX as u64 - 1), Some(i64::MAX as u64));
    assert_eq!(next_order(i64::MAX as u64), None);
    assert_eq!(next_order(u64::MAX), None);
}

#[tokio::test]
async fn receipt_is_published_after_required_fences_and_audit() {
    use QueuedWrite::{Audit, Receipt, Resources, SourceAndLane};

    let mut writes = Vec::new();
    apply_receipt(&mut writes, Some(17), |writes, step| async move {
        writes.push(step);
        Ok::<_, &'static str>(writes)
    })
    .await
    .unwrap();
    assert_eq!(writes, [Resources, SourceAndLane, Audit(17), Receipt]);

    let mut writes = Vec::new();
    let outcome = apply_receipt(&mut writes, Some(17), |writes, step| async move {
        let refused = step == SourceAndLane;
        writes.push(step);
        if refused {
            Err("stale fence")
        } else {
            Ok(writes)
        }
    })
    .await;
    assert_eq!(outcome, Err("stale fence"));
    assert_eq!(writes, [Resources, SourceAndLane]);

    let mut writes = Vec::new();
    apply_receipt(&mut writes, None::<u64>, |writes, step| async move {
        writes.push(step);
        Ok::<_, &'static str>(writes)
    })
    .await
    .unwrap();
    assert_eq!(writes, [Resources, SourceAndLane, Receipt]);
}
