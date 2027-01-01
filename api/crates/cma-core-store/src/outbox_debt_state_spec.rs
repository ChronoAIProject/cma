verus! {

pub open spec fn debt_counter_ceiling(attempts: u64, revision: Option<u64>, exhausted: bool) -> bool {
    exhausted == (attempts == 9223372036854775807u64 || revision == Some(9223372036854775807u64))
}

pub open spec fn debt_settlement_phase(phase: DebtPhase, settlement: bool, result: bool) -> bool {
    result == (settlement ==> phase is Settled)
}

pub open spec fn mint_guard_resolution(state: &DebtState) -> bool {
    let ready = state.has_reservation;
    let unlinked = !state.has_successor;
    let no_receipt = !state.has_settlement;
    !state.has_source_guard && match state.phase {
        DebtPhase::GuardPending => unlinked && state.resolution.is_none(),
        DebtPhase::Pending | DebtPhase::DeadLetter =>
            ready && unlinked && (state.resolution matches Some(resolution) && resolution is RollbackActivated),
        DebtPhase::Settled => match state.resolution {
            Some(resolution) => match resolution {
                GuardResolution::GuardClearedOnSuccess => ready && no_receipt,
                GuardResolution::TransferredTo { .. } => ready && unlinked && no_receipt,
                GuardResolution::DispatchNeverReserved { .. } => !ready && unlinked && no_receipt,
                GuardResolution::RollbackActivated => ready && unlinked,
            },
            None => false,
        },
    }
}

pub open spec fn debt_resolution_rule(state: &DebtState, result: bool) -> bool {
    let has_guard_evidence = state.resolution.is_some() || state.has_reservation || state.has_successor;
    result == match state.class {
        DebtClass::MintGuard => mint_guard_resolution(state),
        DebtClass::PoolClaimCleanup => {
            &&& state.sandbox_origin
            &&& !state.has_source_guard && !has_guard_evidence
            &&& (state.phase is Settled ==> state.has_settlement)
        },
        _ => {
            &&& !(state.phase is GuardPending) && !has_guard_evidence
            &&& (state.has_source_guard ==> (state.class is CredentialRevoke && state.sandbox_origin))
        },
    }
}

}
