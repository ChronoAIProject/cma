verus! {
pub open spec fn debt_envelope_rule(id: &str, key: &str, expected: &str, shard: i64, expected_shard: i64, attempts: i64, result: bool) -> bool {
    result <==> (id@ == expected@ && key@ == expected@ && shard == expected_shard && attempts >= 0)
}
pub open spec fn debt_origin_lineage_rule(resource: bool, same_sandbox: bool, admitted: u64, write: u64, result: bool) -> bool {
    result <==> ((resource ==> same_sandbox) && 0 < admitted <= write)
}
pub open spec fn sealed_credential_roster_rule(owner: bool, sandbox: bool, unique: usize, entries: usize, exact_targets: bool, result: bool) -> bool {
    result <==> (owner && sandbox && unique > 0 && unique == entries && exact_targets)
}
pub open spec fn sealed_credential_entry_rule(connection_valid: bool, grant_time: Option<u64>, issuance: bool, has_connection: bool, result: bool) -> bool {
    result <==> (connection_valid && (grant_time.is_some() ==> grant_time.unwrap() > 0) && ((has_connection || grant_time.is_some()) ==> issuance))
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
