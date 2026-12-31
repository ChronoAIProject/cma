verus! {
use vstd::string::StringSliceAdditionalSpecFns;
pub open spec fn debt_envelope_rule(id: &str, key: &str, expected: &str, shard: i64, expected_shard: i64, attempts: i64, result: bool) -> bool {
    result <==> (id@ == expected@ && key@ == expected@ && shard == expected_shard && attempts >= 0)
}
pub open spec fn debt_origin_lineage_rule(resource: bool, same_sandbox: bool, admitted: u64, write: u64, result: bool) -> bool {
    result <==> ((resource ==> same_sandbox) && 0 < admitted <= write)
}
pub open spec fn sealed_credential_roster_rule(owner: bool, sandbox: bool, unique: usize, entries: usize, exact_targets: bool, result: bool) -> bool {
    result <==> (owner && sandbox && unique > 0 && unique == entries && exact_targets)
}
pub open spec fn sealed_credential_entry_rule(connection: Option<&str>, grant_time: Option<u64>, issuance: bool, result: bool) -> bool {
    let reference_ok = match connection {
        Some(reference) => 0 < reference.spec_bytes().len() <= 128
            && !(exists |i: int| 0 <= i < reference@.len() && (#[trigger] reference@[i]).is_whitespace()),
        None => true,
    };
    result <==> (reference_ok && (grant_time.is_some() ==> grant_time.unwrap() > 0)
        && ((connection.is_some() || grant_time.is_some()) ==> issuance))
}
pub open spec fn sealed_issuance_provider_rule(
    target: SealedIssuanceTarget<'_>,
    issuance_operation: &str,
    issuance_digest: &str,
    generation: u64,
    selected: Option<&str>,
) -> bool {
    let allowed = 0 < generation <= i64::MAX as u64;
    match target {
        SealedIssuanceTarget::Key(provider) =>
            (selected == Some(provider) && allowed) || (selected is None && !allowed),
        SealedIssuanceTarget::Mint { operation, provider, digest } => {
            let exact = allowed && operation@ == issuance_operation@ && digest@ == issuance_digest@;
            (selected == Some(provider) && exact) || (selected is None && !exact)
        },
    }
}
pub open spec fn prepared_home_released_rule(released: bool, cleanup: Option<bool>, result: bool) -> bool {
    result <==> (released && cleanup != Some(false))
}
pub open spec fn slot_release_lineage_rule(same_operation: bool, released: u64, admitted: u64, current: u64, result: bool) -> bool {
    result <==> (admitted <= current && (same_operation ==> released == admitted) && (!same_operation ==> released < admitted))
}
pub open spec fn migrated_mint_payable_rule(mint: bool, keys: usize, unobserved: bool, result: bool) -> bool {
    result <==> (mint && keys == 0 && !unobserved)
}
pub open spec fn retirement_reservation_fence_rule(first: u64, retire: u64, reference: u64, result: bool) -> bool {
    result <==> (first <= reference < retire)
}
pub open spec fn failed_home_dispatch_rule(sandbox: bool, op: bool, fence: bool, marker: bool, single_send: bool, result: bool) -> bool {
    result <==> (sandbox && op && fence && marker && single_send)
}
}
