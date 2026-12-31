verus! {

pub open spec fn access_live_lease_query_rule(id: &str, token: &str, holder: &str, now: i64, schema: i64, result: LiveLease) -> bool {
    &&& result.id@ == id@
    &&& result.lease_id@ == id@
    &&& result.token@ == token@
    &&& result.holder@ == holder@
    &&& (result.schema, result.after) == (schema, now)
    &&& result.comparison@ == "$gt"@
}

pub open spec fn access_claimable_query_rule(now: i64, pending_cutoff: &str, result: Claimable) -> bool {
    &&& result.phases@[0]@ == "pending"@
    &&& result.phases@[1]@ == "connecting"@
    &&& result.phases@[2]@ == "waiting_quiet"@
    &&& result.phases@[3]@ == "updating"@
    &&& result.phases@[4]@ == "pausing"@
    &&& result.phases@[5]@ == "granting"@
    &&& result.phases@[6]@ == "reviving"@
    &&& result.phases@[7]@ == "notifying"@
    &&& result.phase_membership@ == "$in"@
    &&& result.retry_through == now
    &&& (result.lease_options@[0] matches ClaimLease::Missing(field)
        && field@ == "record.lease"@)
    &&& (result.lease_options@[1] matches ClaimLease::Expired(field, comparison, sample)
        && field@ == "record.lease.expires_at"@ && comparison@ == "$lte"@ && sample == now)
    &&& result.pending_through@ == pending_cutoff@
    &&& result.pending@ == "pending"@
    &&& result.pending_comparison@ == "$ne"@
    &&& result.cutoff_comparison@ == "$lte"@
    &&& result.conjunction@ == "$and"@
    &&& result.alternative@ == "$or"@
}

pub open spec fn access_claim_order_query_rule(result: ClaimOrder) -> bool {
    &&& result.retry.0@ == "record.retry_at"@
    &&& result.creation.0@ == "record.created_at"@
    &&& result.identity.0@ == "_id"@
    &&& (result.retry.1, result.creation.1, result.identity.1) == (1, 1, 1)
}

pub open spec fn access_replacement_query_rule<L>(id: &str, revision: u64, schema: i64, lease: L, result: Option<Replacement<L>>) -> bool {
    match result {
        None => revision > i64::MAX as u64,
        Some(plan) => {
            &&& plan.id@ == id@
            &&& plan.schema == schema
            &&& plan.revision as int == revision as int
            &&& plan.lease == lease
        },
    }
}

}
