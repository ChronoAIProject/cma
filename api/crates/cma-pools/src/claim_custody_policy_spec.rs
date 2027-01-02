use crate::claim_cleanup_policy::cleanup_pool_id_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn pool_claim_adopted_evidence_rule(
    debt_key: &str, observed_key: Option<&str>, status: Option<&str>,
    evidence: Option<&str>, adopted: bool,
) -> bool {
    adopted <==> {
        &&& observed_key matches Some(observed) && observed@ == debt_key@
        &&& status matches Some(status) && status@ == "settled"@
        &&& evidence matches Some(evidence) && evidence@ == "pool_claim_adopted"@
    }
}

pub open spec fn pool_claim_adoption_identity_rule(
    claim_key: &str, authority_pool: Option<&str>, stored_claim_key: &str, stored_pool: &str,
    matches: bool,
) -> bool {
    matches <==> claim_key@ == stored_claim_key@
        && (authority_pool matches Some(pool) ==> pool@ == stored_pool@)
}

pub open spec fn pool_claim_custody_rule(
    existing_guard: Option<OutboxStatus>,
    lease_held: bool,
    adoption: Option<bool>,
    result: PoolClaimCustodyDecision,
) -> bool {
    let settled = existing_guard matches Some(status) && status is Settled;
    let pending_guard = existing_guard matches Some(status) && status is GuardPending;
    &&& result is Admit <==> existing_guard is None && !lease_held
    &&& result is Replay <==>
        ((existing_guard is None || pending_guard) && lease_held)
            || (settled && !lease_held && adoption == Some(true))
    &&& result is ReadAdoption <==> settled && !lease_held && adoption is None
    &&& result is Mismatch <==> pending_guard && !lease_held
    &&& result is Closed <==>
        (existing_guard matches Some(status) && (status is Pending || status is DeadLetter))
            || (settled && (lease_held || adoption == Some(false)))
}


pub open spec fn fast_pool_claim_identifiers(input: &FastPoolClaimInput<'_>) -> bool {
    &&& cleanup_pool_id_rule(input.sandbox_id, true)
    &&& cleanup_pool_id_rule(input.owner_id, true)
    &&& cleanup_pool_id_rule(input.op_id, true)
    &&& cleanup_pool_id_rule(input.claim_key, true)
    &&& cleanup_pool_id_rule(input.pool_id, true)
    &&& cleanup_pool_id_rule(input.claim_name, true)
}

pub open spec fn fast_pool_claim_rule(input: &FastPoolClaimInput<'_>, result: Option<i64>) -> bool {
    let eligible =
        (input.resource_sandbox matches Some(resource) && resource@ == input.sandbox_id@)
            && (0 < input.op_fence <= input.write_fence <= i64::MAX as u64)
            && (!input.prepared_refill || input.owner_id@ == "__cma_system_warm_pool__"@)
            && fast_pool_claim_identifiers(input);
    &&& (result is Some) <==> eligible
    &&& result matches Some(fence) ==> fence as int == input.op_fence as int
}

pub open spec fn canonical_pool_claim_name(raw: &str) -> Seq<char> {
    let prefix = "cma-claim-".spec_bytes();
    let bytes = raw.spec_bytes();
    if bytes.len() >= prefix.len()
        && (forall |i: int| 0 <= i < prefix.len() ==> #[trigger] bytes[i] == prefix[i])
    {
        raw@
    } else {
        "cma-claim-"@ + raw@
    }
}

pub open spec fn claim_target_admission_rule(
    pool_id: &str,
    mode: WarmPoolMode,
    status: WarmPoolStatus,
    replicas: u32,
    prepared_refill: bool,
    allow_cold_fallback: bool,
    lane: ClaimBootstrapLane<'_>,
    result: ClaimTargetAdmission,
) -> bool {
    let enabled_default = mode is LaneDefault && replicas > 0;
    let direct_cold = mode is OnDemandCold && !prepared_refill;
    let bootstrap = enabled_default && status is Preparing;
    let sole = lane matches ClaimBootstrapLane::Observed { active_default, candidate }
        && active_default is None
        && (candidate matches Some(id) ==> id@ == pool_id@);
    let read = bootstrap && lane is Unread;
    let increment = status is Active && (enabled_default || direct_cold);
    let promote = bootstrap && allow_cold_fallback && sole;
    &&& (result is ReadBootstrapLane) <==> read
    &&& (result is IncrementActive) <==> increment
    &&& (result is PromoteBootstrap) <==> promote
    &&& (result is Refuse) <==> !(read || increment || promote)
}

pub open spec fn normalized_pool_claim_name_rule(raw: &str, result: String) -> bool {
    result@ == canonical_pool_claim_name(raw)
}

pub open spec fn pool_claim_replay_identity_rule(
    stored: PoolClaimIdentity<'_>, requested: PoolClaimIdentity<'_>, result: bool,
) -> bool {
    result <==> (stored.pool_id@ == requested.pool_id@
        && stored.sandbox_id@ == requested.sandbox_id@
        && stored.owner_id@ == requested.owner_id@
        && stored.op_id@ == requested.op_id@
        && stored.origin_fence == requested.origin_fence
        && canonical_pool_claim_name(stored.claim_name) == requested.claim_name@)
}

pub open spec fn pool_claim_parent_receipt_rule(
    write: PoolClaimParentWrite, receipt: PoolClaimParentReceipt,
    fence: Option<PoolClaimFenceReadback>, result: PoolClaimParentDecision,
) -> bool {
    let guarded_supersession = write is Guard && receipt is Superseded;
    let needs_read = guarded_supersession && fence is None;
    let stale = receipt is StaleFence || guarded_supersession && (fence matches Some(value) && value is StaleFence);
    &&& (result is Accept) <==> receipt is Applied
    &&& (result is RefuseStaleFence) <==> stale
    &&& (result is ReadFence) <==> needs_read
    &&& (result is RefuseSuperseded) <==> receipt is Superseded && !needs_read && !stale
}

}
