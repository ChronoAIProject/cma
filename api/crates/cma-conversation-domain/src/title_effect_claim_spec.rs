verus! {

pub open spec fn title_effect_claim_rule(
    intent: TitleClaimIdentity<u64>,
    claim: TitleClaimIdentity<Option<u64>>,
    generate: bool,
    matched: bool,
) -> bool {
    matched <==> {
        &&& generate
        &&& claim.agent@ =~= intent.agent@
        &&& claim.holder@ =~= intent.holder@
        &&& claim.token@ =~= intent.token@
        &&& claim.acquired_ms matches Some(acquired) && acquired == intent.acquired_ms
        &&& claim.expires_ms matches Some(expires) && expires == intent.expires_ms
    }
}

pub open spec fn title_retry_rule(attempts: u32, multiplier: u64) -> bool {
    &&& attempts <= 1 ==> multiplier == 1
    &&& attempts == 2 ==> multiplier == 2
    &&& attempts >= 3 ==> multiplier == 4
}

}
