verus! {
pub open spec fn original_home_dispatch_rule(
    request: HomeRequestFacts<'_>, sandbox: &str, dispatch: (u64, &str), origin: (u64, &str), generation: u64, result: bool
) -> bool {
    exists|fence: bool| #[trigger] crate::outbox_home_rules::home_dispatch_fence_rule(dispatch, origin, generation, fence)
        && (result <==> (request.valid && request.scoped && !request.native && request.sandbox@ == sandbox@ && fence))
}
pub open spec fn confirmed_home_target_rule(
    home: &str, sandbox: &str, receipt: bool, allocation: (&str, &str), evidence: ConfirmedHomeEvidence<'_>, result: bool
) -> bool {
    &&& result ==> home@ == sandbox@ && receipt
    &&& home@ == sandbox@ && receipt ==> match evidence {
        ConfirmedHomeEvidence::Native { valid, member, member_uid } => exists|same: bool|
            #[trigger] crate::outbox_home_rules::confirmed_home_allocation_rule(allocation.0, allocation.1, member, member_uid, same)
                && (result <==> (valid && same)),
        ConfirmedHomeEvidence::Ordinary { reference, generation } =>
            result <==> (reference@ == allocation.0@ && generation@ == allocation.1@),
    }
}
pub open spec fn home_reservation_target_rule(home: &str, sandbox: &str, valid: bool, claim: Option<bool>, result: bool) -> bool {
    result <==> (home@ == sandbox@ && valid && claim != Some(false))
}
pub open spec fn home_reservation_finality_rule(evidence_id: &str, valid: bool, claim: Option<bool>, extends: bool, result: bool) -> bool {
    exists|fits: bool| #[trigger] crate::outbox_home_rules::home_evidence_id_size_rule(evidence_id, fits)
        && (result <==> (fits && valid && extends && claim != Some(false)))
}
pub open spec fn home_target_finality_rule(
    target: bool, evidence_id: &str, named: bool, debt_key: &str, shown: HomeProof<'_>, result: bool
) -> bool {
    exists|fits: bool| #[trigger] crate::outbox_home_rules::home_evidence_id_size_rule(evidence_id, fits)
        && (result <==> (target && named && fits && match shown {
            HomeProof::Confirmed => true,
            HomeProof::Dispatched { valid, original, operation, receipt_id } =>
                valid && original && operation@ == debt_key@
                    && receipt_id is Some && receipt_id->0@ == evidence_id@,
            HomeProof::Reservation { finished } => finished,
            HomeProof::Mismatched => false,
        }))
}
pub open spec fn mint_guard_payload_rule(sandbox: bool, fields: usize, key: &str, derived: &str, result: bool) -> bool {
    result <==> (sandbox && fields == 1 && key@ == derived@)
}
pub open spec fn mint_guard_identity_rule(sandbox: bool, debt_key: (&str, &str), mint_key: (&str, &str), result: bool) -> bool {
    result <==> (sandbox && debt_key.0@ == debt_key.1@ && mint_key.0@ == mint_key.1@)
}
pub open spec fn historical_home_recorded_rule(home: bool, runtime: bool, reservation: bool, result: bool) -> bool {
    !result <==> (!home && !runtime && !reservation)
}
pub open spec fn historical_generation_rule(generation: i64, result: bool) -> bool {
    result <==> generation as int >= 1
}
pub open spec fn historical_field_recorded_rule(stored: bool, null_is_absent: bool, null: bool, result: bool) -> bool {
    result <==> (stored && (null_is_absent ==> !null))
}
pub open spec fn historical_home_is_complete_rule(digest: bool, full: bool, pool: bool, authority: bool, result: bool) -> bool {
    !result <==> (!digest && !full && !pool && !authority)
}
pub open spec fn reference_only_receipt_rule(native: bool, full: bool, authority: bool, result: bool) -> bool {
    !result <==> (native || full || authority)
}
pub open spec fn historical_pool_identity_rule(pool: HistoricalPool, result: bool) -> bool {
    result <==> {
        &&& pool.home && pool.policy && pool.generation >= 1
        &&& pool.cleanup != Some(false) && pool.claims_agree != Some(false)
        &&& pool.claim matches Some(claim) ==> claim == (true, true)
        &&& pool.cleanup_claim matches Some(claim) ==> claim == (true, true)
    }
}
pub open spec fn historical_receipt_claims_rule(request: bool, claim: Option<bool>, cleanup_claim: Option<bool>, result: bool) -> bool {
    result <==> (request && claim != Some(false) && cleanup_claim != Some(false))
}
pub open spec fn same_generation_rule(recorded: i64, requested: i64, result: bool) -> bool {
    result <==> recorded as int == requested as int
}
pub open spec fn native_origin_is_valid_rule(claim: bool, request: bool, attachment: bool, result: bool) -> bool {
    !result <==> (!claim || !request || !attachment)
}
pub open spec fn identities_valid_rule(values: &[&str], result: bool) -> bool {
    if result {
        forall|i: int| 0 <= i < values@.len() ==> crate::outbox_claim_metadata::outbox_claim_member_rule(#[trigger] values@[i], true)
    } else {
        exists|i: int| 0 <= i < values@.len() && crate::outbox_claim_metadata::outbox_claim_member_rule(#[trigger] values@[i], false)
    }
}
pub open spec fn home_group_finality_rule(targets: usize, finals: &[bool], result: bool) -> bool {
    result <==> {
        &&& targets == finals@.len() && finals@.len() > 0
        &&& forall|i: int| 0 <= i < finals@.len() ==> #[trigger] finals@[i]
    }
}
pub open spec fn not_refused_rule(answer: Option<bool>, result: bool) -> bool {
    result <==> answer != Some(false)
}
}
