use cma_core_store::work_schema::settled_rollback::{
    finality::{lease_confirms_rollback, sandbox_eligible, RollbackFinality},
    rules::ReceiptBounds,
};
use cma_sandbox_domain::lease::{LeaseObservation, MajorOpKind};
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::OpExecPhase;
use vstd::prelude::*;

verus! {
    pub fn check_sandbox_eligibility(status: SandboxStatus) {
        let busy = sandbox_eligible(status, true, false);
        assert(!busy);
        let active = sandbox_eligible(SandboxStatus::Active, false, false);
        let paused = sandbox_eligible(SandboxStatus::Paused, false, false);
        let rotating = sandbox_eligible(SandboxStatus::Rotating, false, false);
        let pending = sandbox_eligible(SandboxStatus::Paused, false, true);
        assert(active && paused && !rotating && !pending); // checks settled_rollback_sandbox_eligible with settled_rollback_finality_client::check_sandbox_eligibility in settled_rollback_finality::rollback_only_starts_from_quiescent_active_or_paused_state
    }

    pub fn check_lease_finality(
        lease: &LeaseObservation<'_>, receipt: RollbackFinality<'_>, boot: Option<&str>, high_water: u64,
    ) {
        let missing_terminal = lease_confirms_rollback(lease, receipt, None, boot, high_water);
        assert(!missing_terminal);
        let current = LeaseObservation {
            id: "update-1", kind: MajorOpKind::UpdateSandboxImage, fence: 8,
            owner: "member-1", until_ms: 110, deadline_ms: 190,
            phase: OpExecPhase::FencingRollback, origin: 7,
        };
        let evidence = RollbackFinality {
            operation: "update-1", committed_phase: "fencing_rollback", boot_id: Some(Some("boot-1")),
            bounds: ReceiptBounds {
                target_deadline_at_ms: 190, write_fence: 8, origin_fence: 7, generation: 4,
            },
        };
        let exact = lease_confirms_rollback(&current, evidence, Some(8), Some("boot-1"), 4);
        let changed_boot = lease_confirms_rollback(&current, evidence, Some(8), Some("other"), 4);
        let absent_boot = lease_confirms_rollback(&current, evidence, Some(8), None, 4);
        assert(!changed_boot && !absent_boot);
        let later = LeaseObservation {
            id: "revive-1", kind: MajorOpKind::ReviveSandbox, fence: 9,
            owner: "member-2", until_ms: 220, deadline_ms: 300,
            phase: OpExecPhase::Executing, origin: 9,
        };
        let history = RollbackFinality { committed_phase: "executing", ..evidence };
        let confirmed = lease_confirms_rollback(&later, history, Some(9), Some("boot-2"), 5);
        let wrong_terminal = lease_confirms_rollback(&later, history, Some(8), Some("boot-2"), 5);
        let future_generation = lease_confirms_rollback(&later, history, Some(9), Some("boot-2"), 3);
        assert(exact && confirmed && !wrong_terminal && !future_generation); // checks settled_rollback_lease_finality with settled_rollback_finality_client::check_lease_finality in settled_rollback_finality::rollback_requires_the_original_attempt_or_a_strictly_later_lease
    }
}
