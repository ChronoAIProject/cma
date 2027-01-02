use cma_operation_runner::fenced_timeout::{
    delete_agent_rules::DeleteClaimStore, delete_settlement_rules::*,
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::AgentStatus,
};

#[test]
fn claim_keeps_the_original_deadline_and_effect_fence() {
    let lease = ActiveOpLease::successor(
        None,
        "delete".into(),
        MajorOpKind::DeleteAgent,
        "owner".into(),
        100,
    )
    .unwrap();
    let seen = lease.observe();
    let expiry = seen.until_ms;
    let deadline = seen.deadline_ms;
    let original_fence = seen.origin;

    let claim =
        |store, member: &str, now| delete_lease_write(store, &lease, member.into(), now, 5_000);
    assert!(matches!(
        claim(DeleteClaimStore::Memory, "owner", expiry - 1),
        DeleteLeaseWrite::Hold
    ));
    assert!(matches!(
        claim(DeleteClaimStore::Mongo, "other", expiry - 1),
        DeleteLeaseWrite::Hold
    ));
    let DeleteLeaseWrite::Replace(renewed) = claim(DeleteClaimStore::Mongo, "owner", expiry - 1)
    else {
        panic!("a live Mongo owner renews");
    };
    assert_eq!(renewed.op_fence, lease.op_fence);
    assert_eq!(renewed.owner_member, "owner");
    for (store, member) in [
        (DeleteClaimStore::Mongo, "other"),
        (DeleteClaimStore::Memory, "owner"),
    ] {
        let DeleteLeaseWrite::Replace(replaced) = claim(store, member, expiry) else {
            panic!("custody expires at equality");
        };
        assert_eq!(replaced.owner_member, member);
        assert_eq!(replaced.op_fence, lease.op_fence + 1);
        assert_eq!(replaced.originating_fence(), original_fence);
        assert_eq!(replaced.deadline_at_ms, deadline);
        assert_eq!(replaced.op_id, lease.op_id);
    }
}

#[test]
fn memory_purge_receipt_requires_the_exact_slot_key_and_fence() {
    for (authority_fence, slot, operation, active_turn, expected) in [
        (6, "agt", "original", None, true),
        (5, "agt", "original", None, false),
        (6, "other", "original", None, false),
        (6, "agt", "successor", None, false),
        (6, "agt", "original", Some(1), false),
    ] {
        assert_eq!(
            delete_memory_receipt(
                DeleteMemoryReceipt {
                    authority_fence,
                    slot,
                    operation,
                    active_turn
                },
                6,
                "agt",
                "original"
            ),
            expected,
        );
    }
}

#[test]
fn memory_records_only_the_deleting_to_deleted_witness() {
    assert!(delete_memory_witness(
        AgentStatus::Deleting,
        AgentStatus::Deleted
    ));
    assert!(!delete_memory_witness(
        AgentStatus::Deleted,
        AgentStatus::Deleted
    ));
    assert!(!delete_memory_witness(
        AgentStatus::Deleting,
        AgentStatus::Deleting
    ));
}
