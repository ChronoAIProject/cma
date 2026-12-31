verus! {
pub open spec fn outbox_claim_revision_rule(raw: Option<i64>, result: Option<u64>) -> bool {
    match result {
        None => raw.is_none() || raw.unwrap() <= 0,
        Some(revision) => raw.is_some() && raw.unwrap() > 0 && revision == raw.unwrap(),
    }
}
pub open spec fn outbox_claim_metadata_rule(shape: ClaimShape, revision_present: bool, revision: bool, member: bool, expiry: bool, marker: bool, result: bool) -> bool {
    result <==> (((shape is Missing) && (!revision_present || revision)) || ((shape is Document) && revision && member && expiry && marker))
}
pub open spec fn outbox_counter_exhaustion_rule(attempts: u64, revision: Option<u64>, result: bool) -> bool {
    result <==> (attempts == i64::MAX as u64 || revision == Some(i64::MAX as u64))
}
pub open spec fn outbox_mint_anchor_rule(activated: Option<i64>, dispatched: Option<i64>, result: Option<i64>) -> bool {
    match result {
        None => activated.is_none() && dispatched.is_none(),
        Some(value) => (activated == Some(value) || dispatched == Some(value))
            && (activated.is_none() || value >= activated.unwrap())
            && (dispatched.is_none() || value >= dispatched.unwrap()),
    }
}
pub open spec fn credential_custody_action_rule(lineage: bool, sealed: bool, parent: bool, result: CustodyAction) -> bool {
    match result {
        CustodyAction::Ordinary => !lineage && !sealed,
        CustodyAction::Fence => (lineage || sealed) && parent,
        CustodyAction::Superseded => (lineage || sealed) && !parent,
    }
}
pub open spec fn refill_guard_rule(creator: bool, prepared: bool, claim: bool, current: bool, result: bool) -> bool {
    result <==> (creator && prepared && claim && current)
}
pub open spec fn historical_credential_evidence_rule(mint: bool, keys: usize, unobserved: bool, result: bool) -> bool {
    result <==> (mint || keys > 0 || unobserved)
}
pub open spec fn linked_guard_scope_rule(resource: bool, owner: bool, sandbox: bool, origin: u64, successor: u64, result: bool) -> bool {
    result <==> (resource && owner && sandbox && origin < successor)
}
pub open spec fn valid_compensation_phase(input: DebtPhaseEvidence) -> bool {
    let terminal = input.phase is Settled;
    let mint = (input.class is MintGuard) && !input.source
        && (((input.phase is Guard) && (input.resolution is Missing) && !input.successor)
        || (terminal && (input.resolution is Cleared) && input.reservation && !input.settlement)
        || (terminal && (input.resolution is Transferred) && input.reservation && !input.successor && !input.settlement)
        || (terminal && (input.resolution is NeverReserved) && !input.reservation && !input.successor && !input.settlement)
        || (!(input.phase is Guard) && (input.resolution is Rollback) && input.reservation && !input.successor));
    let pool = (input.class is PoolCleanup) && input.sandbox_origin && !input.source
        && (input.resolution is Missing) && !input.reservation && !input.successor
        && (!terminal || input.settlement);
    let ordinary = ((input.class is Credential) || (input.class is Other))
        && !(input.phase is Guard) && (input.resolution is Missing)
        && !input.reservation && !input.successor
        && (!input.source || ((input.class is Credential) && input.sandbox_origin));
    mint || pool || ordinary
}
pub open spec fn outbox_debt_phase_rule(input: DebtPhaseEvidence, result: Result<(), PhaseRefusal>) -> bool {
    let misplaced = !(input.phase is Settled) && input.settlement;
    match result {
        Ok(()) => !misplaced && valid_compensation_phase(input),
        Err(PhaseRefusal::SettlementOutsideTerminal) => misplaced,
        Err(PhaseRefusal::Resolution) => !misplaced && !valid_compensation_phase(input),
    }
}
}
