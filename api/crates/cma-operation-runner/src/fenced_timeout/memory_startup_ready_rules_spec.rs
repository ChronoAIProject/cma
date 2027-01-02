verus! {

pub open spec fn memory_ready_custody(lease: &ActiveOpLease, claim: &ActiveOpLease) -> bool {
    &&& lease.phase is Executing
    &&& lease.phase == claim.phase
    &&& lease.op_id@ == claim.op_id@
    &&& lease.op_kind == claim.op_kind
    &&& lease.op_fence == claim.op_fence
    &&& lease.owner_member@ == claim.owner_member@
    &&& (exists|origin: u64| #[trigger] cma_sandbox_domain::lease::lease_origin_rule(lease, origin)
        && cma_sandbox_domain::lease::lease_origin_rule(claim, origin))
    &&& lease.deadline_at_ms == claim.deadline_at_ms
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
            if lease.op_fence > claim.op_fence {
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
