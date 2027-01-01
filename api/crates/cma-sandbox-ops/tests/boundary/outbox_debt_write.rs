use cma_sandbox_ops::outbox_debt_write_rules::*;
use cma_sandbox_ops::outbox_retire_plan_rules::RetirementResourceKind;
use cma_types::OutboxStatus::{self, DeadLetter, GuardPending, Pending, Settled};

const PHASES: [OutboxStatus; 4] = [GuardPending, Pending, Settled, DeadLetter];

#[test]
fn debt_lease_text_rule() {
    let allowed = ["retiring", "retired"];
    assert!(debt_lease_text(&allowed, "retiring"));
    assert!(debt_lease_text(&allowed, "retired"));
    assert!(!debt_lease_text(&allowed, "failed"));
    assert!(!debt_lease_text(&allowed, "retire"));
    assert!(!debt_lease_text(&[], ""));
}

#[test]
fn debt_parent_read_rule() {
    let read = |kind, stored| debt_parent_read(kind, stored, "sandbox");
    use RetirementResourceKind::{Agent, Sandbox, Workspace};
    assert_eq!(read(Sandbox, None), DebtParentRead::Itself);
    assert_eq!(read(Sandbox, Some("other")), DebtParentRead::Itself);
    for child in [Workspace, Agent] {
        assert_eq!(read(child, Some("sandbox")), DebtParentRead::Sandbox);
        assert_eq!(read(child, Some("other")), DebtParentRead::Foreign);
        assert_eq!(read(child, None), DebtParentRead::Foreign);
    }
}

#[test]
fn debt_row_lookup_rule() {
    assert!(debt_row_lookup(None));
    assert!(debt_row_lookup(Some(true)));
    assert!(!debt_row_lookup(Some(false)));
}

#[test]
fn guard_debt_stands_rule() {
    assert!(guard_debt_stands(None));
    assert_eq!(
        PHASES.map(|phase| guard_debt_stands(Some(phase))),
        [true, false, false, false]
    );
}

#[test]
fn payable_debt_stands_rule() {
    assert!(payable_debt_stands(None));
    assert_eq!(
        PHASES.map(|phase| payable_debt_stands(Some(phase))),
        [false, true, true, true]
    );
}

#[test]
fn guard_resolution_write_rule() {
    use GuardResolutionWrite::{Kept, Superseded, Write};
    let all = |recorded, due| PHASES.map(|current| guard_resolution_write(recorded, current, due));
    assert_eq!(
        all(None, Some(9)),
        [Write(Pending), Superseded, Superseded, Superseded]
    );
    assert_eq!(
        all(None, None),
        [Write(Settled), Superseded, Superseded, Superseded]
    );
    assert_eq!(all(Some(true), Some(9)), [Superseded, Kept, Kept, Kept]);
    assert_eq!(
        all(Some(true), None),
        [Superseded, Superseded, Kept, Superseded]
    );
    assert_eq!(all(Some(false), Some(9)), [Superseded; 4]);
    assert_eq!(all(Some(false), None), [Superseded; 4]);
}

#[test]
fn mint_dispatch_rule() {
    use MintDispatch::{Conflict, Existing, Reserve, Superseded};
    let all = |recorded| PHASES.map(|current| mint_dispatch(current, recorded));
    assert_eq!(all(None), [Reserve, Superseded, Superseded, Superseded]);
    assert_eq!(
        all(Some(true)),
        [Existing, Superseded, Superseded, Superseded]
    );
    assert_eq!(
        all(Some(false)),
        [Conflict, Superseded, Superseded, Superseded]
    );
}

#[test]
fn dispatch_time_left_rule() {
    let lease = layer2_core::sandbox::lifecycle::ActiveOpLease::LEASE_DURATION;
    let before = (lease / 2).as_millis() as i64;
    assert_eq!(dispatch_time_left(lease.as_millis() as i64), before);
    assert_eq!(dispatch_time_left(7), 3);
    assert_eq!(dispatch_time_left(0), 0);
    assert_eq!(dispatch_time_left(-9), 0);
    assert_eq!(dispatch_time_left(i64::MAX), i64::MAX / 2);
}

#[test]
fn mint_clears_guard_rule() {
    assert!(mint_clears_guard(Some(true)));
    assert!(!mint_clears_guard(Some(false)));
    assert!(!mint_clears_guard(None));
}

#[test]
fn rollback_slot_released_rule() {
    assert!(rollback_slot_released(Some(true)));
    assert!(!rollback_slot_released(Some(false)));
    assert!(!rollback_slot_released(None));
}

#[test]
fn rollback_guard_rule() {
    assert_eq!(
        rollback_guard(true, 42),
        RollbackGuard::Activate { due_at_ms: 42 }
    );
    assert_eq!(rollback_guard(false, 42), RollbackGuard::NeverDispatched);
}

#[test]
fn preemption_proof_rule() {
    for retire in [0, 7, 8, 9] {
        assert_eq!(preemption_proof(true, 7, retire), PreemptionProof::Stored);
    }
    assert_eq!(preemption_proof(false, 7, 8), PreemptionProof::Direct);
    for (write, retire) in [(7, 7), (7, 9), (7, 0), (u64::MAX, 0)] {
        assert_eq!(
            preemption_proof(false, write, retire),
            PreemptionProof::Superseded
        );
    }
}

#[test]
fn guard_handover_rule() {
    assert_eq!(
        guard_handover(Some("mint")),
        GuardHandover::Transfer("mint")
    );
    assert_eq!(guard_handover::<&str>(None), GuardHandover::NeverDispatched);
}

#[test]
fn home_allocation_record_rule() {
    let pool = layer2_core::warm_pool::SYSTEM_WARM_POOL_OWNER_ID;
    let record = |owner| home_allocation_record(owner, pool);
    assert_eq!(record(pool), HomeAllocationRecord::PreparedHome);
    assert_eq!(record("user"), HomeAllocationRecord::OwnSandbox);
    assert_eq!(record(""), HomeAllocationRecord::OwnSandbox);
    assert_eq!(
        record(&format!("{pool}-2")),
        HomeAllocationRecord::OwnSandbox
    );
}

#[test]
fn debt_batch_rule() {
    assert_eq!(debt_batch(0, false, true), DebtBatch::Empty);
    assert_eq!(debt_batch(0, true, true), DebtBatch::EachAlone);
    assert_eq!(debt_batch(1, false, true), DebtBatch::EachAlone);
    assert_eq!(debt_batch(2, false, true), DebtBatch::Together);
    assert_eq!(debt_batch(2, false, false), DebtBatch::EachAlone);
}

#[test]
fn debt_batch_together_rule() {
    use DebtBatch::{EachAlone, Empty, Together};
    assert!(debt_batch_together(Together, 2, &[false, false]));
    assert!(!debt_batch_together(EachAlone, 2, &[false, false]));
    assert!(!debt_batch_together(Empty, 0, &[]));
    assert!(!debt_batch_together(Together, 2, &[false]));
    assert!(!debt_batch_together(Together, 2, &[false, false, false]));
    for conflicts in [[true, false, false], [false, true, false], [false, false, true]] {
        assert!(!debt_batch_together(Together, 3, &conflicts));
    }
}

#[test]
fn credential_seal_write_rule() {
    assert_eq!(credential_seal_write(None), CredentialSealWrite::Write);
    assert_eq!(credential_seal_write(Some(true)), CredentialSealWrite::Kept);
    assert_eq!(
        credential_seal_write(Some(false)),
        CredentialSealWrite::Conflict
    );
}
