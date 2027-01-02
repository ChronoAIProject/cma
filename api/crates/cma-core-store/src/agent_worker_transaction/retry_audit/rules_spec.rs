verus! {

pub open spec fn audit_fresh_rule(age_nanos: u128, result: bool) -> bool {
    result <==> age_nanos < 3_600_000_000_000
}

pub open spec fn audit_recent_rule(
    recorded: Option<(AuditedAgent, u128)>, current: AuditedAgent, result: bool,
) -> bool {
    result <==> (recorded matches Some((audited, age_nanos))
        && audited.creation_key@ == current.creation_key@
        && audited.fingerprint@ == current.fingerprint@
        && audit_fresh_rule(age_nanos, true))
}

pub open spec fn audits_full_rule(held: usize, result: bool) -> bool {
    result <==> held >= 10_000
}

// Eviction can only cause one more complete audit, so any audit of the greatest age may go.
pub open spec fn oldest_audit_rule(ages_nanos: &[u128], result: Option<usize>) -> bool {
    match result {
        None => ages_nanos@.len() == 0,
        Some(oldest) => {
            &&& oldest < ages_nanos@.len()
            &&& forall |i: int| 0 <= i < ages_nanos@.len() ==> #[trigger] ages_nanos@[i] <= ages_nanos@[oldest as int]
        },
    }
}

}
