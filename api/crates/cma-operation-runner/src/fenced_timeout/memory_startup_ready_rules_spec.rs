verus! {

use cma_sandbox_domain::lease::lease_facts;

pub open spec fn memory_ready_custody(lease: &ActiveOpLease, claim: &ActiveOpLease) -> bool {
    let retained = lease_facts(lease);
    let claimed = lease_facts(claim);
    let retained_origin = if retained.3 is Some { retained.3->0 } else { retained.2 };
    let claimed_origin = if claimed.3 is Some { claimed.3->0 } else { claimed.2 };
    &&& retained.7 is Executing
    &&& retained.7 == claimed.7
    &&& retained.0 == claimed.0
    &&& retained.1 == claimed.1
    &&& retained.2 == claimed.2
    &&& retained.4 == claimed.4
    &&& retained_origin == claimed_origin
    &&& retained.6 == claimed.6
}

pub open spec fn memory_ready_authority_result(
    current: Option<&ActiveOpLease>,
    published: Option<&ActiveOpLease>,
    claim: &ActiveOpLease,
    result: MemoryReadyAuthority,
) -> bool {
    let selected = if current is Some { current } else { published };
    match selected {
        None => result is Missing,
        Some(lease) => {
            if lease_facts(lease).2 > lease_facts(claim).2 {
                result is StaleFence
            } else if memory_ready_custody(lease, claim) {
                result matches MemoryReadyAuthority::Match(observed) && observed == lease
            } else {
                result is Missing
            }
        },
    }
}

pub open spec fn memory_ready_step_result(
    observation: MemoryReadyObservation,
    result: MemoryReadyStep,
) -> bool {
    match observation {
        MemoryReadyObservation::Claim(claim) => {
            let exact_epoch = claim.retained_epoch == claim.claimed_epoch;
            if !exact_epoch {
                result is Superseded
            } else if claim.hold_matches is None {
                result is ReadHold
            } else if !claim.hold_matches->0 {
                result is Superseded
            } else if claim.receipt_matches is None {
                result is ReadReceipt
            } else {
                (result is CheckProof <==> claim.receipt_matches->0)
                    && (result is Superseded <==> !claim.receipt_matches->0)
            }
        },
        MemoryReadyObservation::Proof { valid_open, valid_timestamp } => {
            &&& (result is ReadTimestamp <==> valid_open && valid_timestamp is None)
            &&& (result is ReadPinAndPrior <==> valid_open && (valid_timestamp matches Some(valid) && valid))
            &&& (result is InvalidProof <==> !valid_open || (valid_timestamp matches Some(valid) && !valid))
        },
        MemoryReadyObservation::Pinned { pin_matches, prior } => match prior {
            MemoryReadyReplay::Absent => {
                &&& (result is ReadLiveCustody <==> pin_matches)
                &&& (result is Superseded <==> !pin_matches)
            },
            MemoryReadyReplay::Retained { proof_matches, source_matches, readback } => {
                let exact = proof_matches && source_matches;
                &&& (result is Superseded <==> !exact)
                &&& (result is ReadPriorEvidence <==> exact && pin_matches && readback is None)
                &&& (result is Replayed <==> exact && pin_matches && (readback matches Some(matches) && matches))
                &&& (result is Unresolved <==> exact && (!pin_matches || (readback matches Some(matches) && !matches)))
            },
        },
        MemoryReadyObservation::Live { routed_receiver, hierarchy_matches, now_ms, lease_until_ms, deadline_ms } => {
            let live = routed_receiver && (hierarchy_matches matches Some(matches) && matches) && now_ms < lease_until_ms && now_ms < deadline_ms;
            &&& (result is ReadHierarchy <==> routed_receiver && hierarchy_matches is None)
            &&& (result is ReadLog <==> live)
            &&& (result is Superseded <==> !routed_receiver || (hierarchy_matches is Some && !live))
        },
        MemoryReadyObservation::Log { expected, count, head } => {
            let exact = count == Some(expected) && head == Some(expected);
            &&& (result is BuildPostimage <==> exact)
            &&& (result is SequenceConflict <==> !exact)
        },
        MemoryReadyObservation::Command { first } => {
            if first is None {
                result is StageWrites
            } else {
                let command = first->0;
                if command.has_release {
                    result is Superseded
                } else if command.command_key_matches is None {
                    result is ReadCommandKey
                } else if !command.command_key_matches->0 {
                    result is Superseded
                } else if command.record_matches is None {
                    result is ReadCommandRecord
                } else {
                    (result is StageWrites <==> command.record_matches->0)
                        && (result is Superseded <==> !command.record_matches->0)
                }
            }
        },
    }
}

pub open spec fn memory_ready_legacy_message_result<T>(binding: Option<Option<&T>>, clear: bool) -> bool {
    clear == (binding is Some && binding->0 is None)
}

pub open spec fn memory_ready_log_slots_result(prior: u64, result: Option<[u64; 2]>) -> bool {
    match result {
        None => prior as int + 2 > u64::MAX as int,
        Some(slots) => slots@[0] as int == prior as int + 1 && slots@[1] as int == prior as int + 2,
    }
}

}
