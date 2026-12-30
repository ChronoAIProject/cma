vstd::prelude::verus! {

use cma_sandbox_domain::lease::{lease_facts, lease_reacquire_rule, lease_takeover_rule, OpExecPhase};
use cma_operation_runner::receiver::{receiver_resource_frame, receiver_quiescence_frame, ReceiverIdentity};

pub open spec fn pause_lineage(lineage: PauseLineage<'_>) -> (Seq<char>, Seq<char>, u8, u64, i64) {
    let lease = lease_facts(lineage.lease);
    let origin = match lease.3 { Some(fence) => fence, None => lease.2 };
    (lineage.sandbox@, lease.0, lease.1 as u8, origin, lease.6)
}

pub open spec fn pause_target(target: PauseTarget<'_>) -> (Seq<char>, Seq<char>, u64, Seq<char>) {
    (target.runtime@, target.boot@, target.generation, target.home@)
}

pub open spec fn pause_authority_result(
    original: PauseLineage<'_>,
    current: PauseLineage<'_>,
    admitted_target: PauseTarget<'_>,
    current_target: PauseTarget<'_>,
    result: bool,
) -> bool {
    result <==> (pause_lineage(current) == pause_lineage(original)
        && pause_target(current_target) == pause_target(admitted_target))
}

pub open spec fn retained_pause_target_result(
    runtime: Option<PauseRuntimeObservation<'_>>, home: Option<&str>, result: Option<PauseTarget<'_>>,
) -> bool {
    match (runtime, home) {
        (Some(PauseRuntimeObservation { runtime, boot: Some(boot), generation: Some(generation) }), Some(home)) =>
            result is Some && pause_target(result->Some_0) == (runtime@, boot@, generation, home@),
        _ => result is None,
    }
}

pub open spec fn observed_pause_lease_result(
    admitted: ReceiverClaim<'_>, sandbox: &str, lease: Option<&ActiveOpLease>,
    runtime: Option<PauseRuntimeObservation<'_>>, home: Option<&str>, result: Option<&ActiveOpLease>,
) -> bool {
    match (lease, runtime, home) {
        (Some(stored), Some(PauseRuntimeObservation { runtime, boot: Some(boot), generation: Some(generation) }), Some(home)) => {
            let original = PauseLineage { sandbox: admitted.sandbox, lease: admitted.lease };
            let current = PauseLineage { sandbox, lease: stored };
            let stored_target = ReceiverQuiescence::RetainedRuntime(ReceiverIdentity { runtime, boot, home });
            if pause_lineage(original) == pause_lineage(current)
                && admitted.generation == generation
                && receiver_quiescence_frame(admitted.target) == receiver_quiescence_frame(stored_target)
            {
                result == Some(stored)
            } else {
                result is None
            }
        },
        _ => result is None,
    }
}

pub open spec fn pause_marker_claim_result(
    admitted: ReceiverClaim<'_>, stored: &ActiveOpLease, requested: ReceiverClaim<'_>, result: bool,
) -> bool {
    let old = lease_facts(requested.lease);
    let new = lease_facts(stored);
    let same_authority = (
        (admitted.sandbox@, admitted.generation, admitted.attempt,
            receiver_resource_frame(admitted.resource), receiver_quiescence_frame(admitted.target))
        == (requested.sandbox@, requested.generation, requested.attempt,
            receiver_resource_frame(requested.resource), receiver_quiescence_frame(requested.target))
        && (new.0, new.1, new.2, new.3, new.4, new.6)
            == (old.0, old.1, old.2, old.3, old.4, old.6)
        && new.5 >= old.5
        && (new.7 == old.7
            || (old.7 == OpExecPhase::Executing && new.7 == OpExecPhase::FencingRollback))
    );
    result <==> (same_authority && admitted.epoch == requested.epoch)
}

pub open spec fn expired_pause_claim_result(
    incumbent: &str,
    receiver: &str,
    expiry_ms: i64,
    now_ms: i64,
    result: ExpiredPauseClaim,
) -> bool {
    (result is Live <==> now_ms < expiry_ms)
        && (result is Reacquire <==> now_ms >= expiry_ms && receiver@ == incumbent@)
        && (result is TakeOver <==> now_ms >= expiry_ms && receiver@ != incumbent@)
}

pub open spec fn pause_lease_advance_result(
    incumbent: &ActiveOpLease, member: Seq<char>, now_ms: i64, result: PauseLeaseAdvance,
) -> bool {
    let facts = lease_facts(incumbent);
    match result {
        PauseLeaseAdvance::StillLive => now_ms < facts.5,
        PauseLeaseAdvance::CannotAdvance => now_ms >= facts.5
            && if member == facts.4 {
                lease_reacquire_rule(incumbent, now_ms, None)
            } else {
                lease_takeover_rule(incumbent, member, now_ms, None)
            },
        PauseLeaseAdvance::Install(next) => now_ms >= facts.5
            && if member == facts.4 {
                lease_reacquire_rule(incumbent, now_ms, Some(next))
            } else {
                lease_takeover_rule(incumbent, member, now_ms, Some(next))
            },
    }
}

pub open spec fn pause_claim_eligible(
    status: SandboxStatus, stored: Option<&ActiveOpLease>, result: Option<&ActiveOpLease>,
) -> bool {
    match stored {
        Some(lease) if status == SandboxStatus::Pausing
            && lease_facts(lease).1 == MajorOpKind::PauseSandbox => result == Some(lease),
        _ => result is None,
    }
}

pub open spec fn pause_admission_lease_result(
    previous: SandboxStatus, staged: SandboxStatus, lease: Option<&ActiveOpLease>,
    result: PauseAdmissionLease<'_>,
) -> bool {
    if previous == SandboxStatus::Active && staged == SandboxStatus::Pausing {
        match lease {
            Some(lease) if lease_facts(lease).1 == MajorOpKind::PauseSandbox =>
                result == PauseAdmissionLease::Park(lease),
            _ => result is Missing,
        }
    } else {
        result is Unchanged
    }
}

pub open spec fn pause_lease_lookup_result(
    expected: &ActiveOpLease, stored: Option<&ActiveOpLease>, result: PauseLeaseLookup<'_>,
) -> bool {
    match stored {
        None => result is Missing,
        Some(incumbent) => if lease_facts(incumbent).2 == lease_facts(expected).2 {
            result == PauseLeaseLookup::Current(incumbent)
        } else {
            result is StaleFence
        },
    }
}

pub open spec fn numbered_claim_install_result(
    successor: &ActiveOpLease, slot: Option<ActiveOpLease>, applied: &ActiveOpLease,
) -> bool {
    lease_facts(applied) == lease_facts(successor)
        && slot is Some
        && lease_facts(&slot->Some_0) == lease_facts(successor)
}

} // verus!
