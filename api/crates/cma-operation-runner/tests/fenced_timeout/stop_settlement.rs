use cma_operation_runner::fenced_timeout::stop_settlement_rules::*;

#[test]
fn stop_history_refuses_overflow_in_order() {
    assert_eq!(
        stop_history(7, 11),
        StopHistory::Stopped {
            revision: 8,
            sequence: 12
        }
    );
    assert_eq!(
        stop_history(u64::MAX, u64::MAX),
        StopHistory::RevisionConflict
    );
    assert_eq!(stop_history(7, u64::MAX), StopHistory::SequenceConflict);
    assert_eq!(
        stop_history(u64::MAX - 1, u64::MAX - 1),
        StopHistory::Stopped {
            revision: u64::MAX,
            sequence: u64::MAX,
        }
    );
}

#[test]
fn stop_retains_only_an_owner_conversation() {
    let conversation = Some("conversation");
    assert_eq!(
        stop_receipt_plan(Some(StopReason::Owner), conversation),
        StopReceiptPlan::KeepOwnerAcknowledgement
    );
    assert_eq!(
        stop_receipt_plan(Some(StopReason::Owner), None),
        StopReceiptPlan::RemoveOwnerAcknowledgement
    );
    assert_eq!(
        stop_receipt_plan(Some(StopReason::BindingRetired), conversation),
        StopReceiptPlan::RemoveOwnerAcknowledgement
    );
    assert_eq!(
        stop_receipt_plan(Some(StopReason::Other), conversation),
        StopReceiptPlan::Refuse
    );
    assert_eq!(
        stop_receipt_plan(None, conversation),
        StopReceiptPlan::Refuse
    );
}

#[test]
fn stop_requires_the_current_slot_and_fence() {
    assert!(stop_slot("a", "stop", 7, "a", "stop", 7, 0));
    assert!(!stop_slot("a", "stop", 7, "a", "stop", 6, 0));
    assert!(!stop_slot("a", "stop", 7, "b", "stop", 7, 0));
    assert!(!stop_slot("a", "stop", 7, "a", "other", 7, 0));
    assert!(!stop_slot("a", "stop", 7, "a", "stop", 7, 1));
}

#[test]
fn stop_does_not_settle_without_history_and_lineage() {
    let mut facts = StopSettlement {
        fence: StopFence::Current,
        parents: None,
        row_matched: None,
        history: None,
        effect_fenced: false,
        lineage_fenced: false,
        keep_receipt: false,
        removed: None,
        companions: None,
    };
    assert_eq!(stop_settlement_step(&facts), StopSettleStep::ReadParents);
    facts.parents = Some(false);
    assert_eq!(stop_settlement_step(&facts), StopSettleStep::Superseded);
    facts.parents = Some(true);
    assert_eq!(stop_settlement_step(&facts), StopSettleStep::MatchRow);
    facts.row_matched = Some(false);
    assert_eq!(stop_settlement_step(&facts), StopSettleStep::Superseded);
    facts.row_matched = Some(true);
    assert_eq!(stop_settlement_step(&facts), StopSettleStep::PublishHistory);
    facts.history = Some(StopPublication::MissingHistory);
    assert_eq!(
        stop_settlement_step(&facts),
        StopSettleStep::SequenceConflict
    );
    facts.history = Some(StopPublication::Recorded);
    assert_eq!(stop_settlement_step(&facts), StopSettleStep::FenceEffect);
    facts.effect_fenced = true;
    assert_eq!(stop_settlement_step(&facts), StopSettleStep::FenceLineage);
    facts.lineage_fenced = true;
    assert_eq!(stop_settlement_step(&facts), StopSettleStep::RemoveReceipt);
    facts.removed = Some(StopFence::Current);
    assert_eq!(
        stop_settlement_step(&facts),
        StopSettleStep::WriteCompanions
    );
    facts.companions = Some(StopFence::Current);
    assert_eq!(stop_settlement_step(&facts), StopSettleStep::Settled);
}
