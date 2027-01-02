verus! {

pub open spec fn prepared_runtime_authority_rule(
    state: WarmSandboxState,
    generation: u64,
    home: Option<PreparedRuntimeHome>,
    stored_runtime: Option<&str>,
    runtime_id: &str,
    result: bool,
) -> bool {
    result <==> {
        &&& !(state is Claimed || state is Retired)
        &&& generation == 1
        &&& (home matches Some(held)
            && !held.released && held.receipt_present
            && (held.native_claim matches Some(claim) && !claim.cleaned && claim.claim_present))
        &&& (stored_runtime is None || (stored_runtime matches Some(stored) && stored@ == runtime_id@))
    }
}

pub open spec fn prepared_home_authority_rule(
    state: WarmSandboxState,
    home: Option<PreparedHomeEvidence>,
    result: bool,
) -> bool {
    result <==> {
        &&& !(state is Claimed || state is Retired)
        &&& (home matches Some(held) && !held.released && held.request_matches)
    }
}

}
