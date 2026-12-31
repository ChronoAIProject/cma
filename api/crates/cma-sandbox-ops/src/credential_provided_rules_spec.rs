verus! {
pub open spec fn supplied_replay_matches_rule(
    expected: SuppliedIdentity<'_>, observed: SuppliedIdentity<'_>, result: bool,
) -> bool {
    result <==> (
        expected.supplied_hash.is_some() && observed.supplied_hash.is_some()
        && (expected.sandbox@, expected.owner@, expected.supplied_hash.unwrap()@, expected.grant_fingerprint@, expected.bearer@)
            == (observed.sandbox@, observed.owner@, observed.supplied_hash.unwrap()@, observed.grant_fingerprint@, observed.bearer@)
    )
}
}
