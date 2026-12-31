verus! {

pub open spec fn pool_provider_label(write: ProviderWrite) -> Seq<char> {
    match write {
        ProviderWrite::NetworkPolicyCreate => "networkpolicy_create"@,
        ProviderWrite::TemplateCreate => "template_create"@,
        ProviderWrite::PoolCreate => "pool_create"@,
        ProviderWrite::PoolPatch => "pool_patch"@,
    }
}

pub open spec fn write_label_rule(write: ProviderWrite, result: &str) -> bool {
    result@ == pool_provider_label(write)
}

pub open spec fn pool_trace_labels(writes: Seq<ProviderWrite>, count: int) -> Seq<char>
    decreases count,
{
    if count <= 0 {
        Seq::empty()
    } else if count == 1 {
        pool_provider_label(writes[0])
    } else {
        pool_trace_labels(writes, count - 1) + seq![','] + pool_provider_label(writes[count - 1])
    }
}

pub open spec fn pool_trace_rendering_rule(writes: Seq<ProviderWrite>, result: Seq<char>) -> bool {
    result == if writes.len() == 0 { "none"@ } else { pool_trace_labels(writes, writes.len() as int) }
}

pub open spec fn pool_decision_label_rule(decision: &PoolWriteDecision, result: &str) -> bool {
    result@ == match decision {
        PoolWriteDecision::RefusedDeleting { .. } => "refused_deleting"@,
        PoolWriteDecision::RefusedStaleFence { .. } => "refused_stale_fence"@,
        PoolWriteDecision::Unchanged { .. } => "unchanged"@,
        PoolWriteDecision::Written { .. } => "written"@,
    }
}

pub open spec fn pool_decision_uid_rule(decision: &PoolWriteDecision, result: Option<&str>) -> bool {
    let uid = match decision {
        PoolWriteDecision::RefusedDeleting { pool_uid }
        | PoolWriteDecision::RefusedStaleFence { pool_uid, .. }
        | PoolWriteDecision::Unchanged { pool_uid }
        | PoolWriteDecision::Written { pool_uid } => *pool_uid,
    };
    result.is_some() == uid.is_some() && (result.is_some() ==> result->Some_0@ == uid->Some_0@)
}

pub open spec fn pool_observed_fence_rule(decision: &PoolWriteDecision, result: Option<u64>) -> bool {
    result == match decision {
        PoolWriteDecision::RefusedStaleFence { observed_fence, .. } => Some(*observed_fence),
        _ => None,
    }
}

pub open spec fn pool_create_sent_rule(
    before: &PoolReconcileTrace, create: ProviderWrite, after: &PoolReconcileTrace,
) -> bool {
    &&& after.writes_attempted@ == before.writes_attempted@.push(create)
    &&& after.creates_unanswered@ == before.creates_unanswered@.push(create)
    &&& after.pool == before.pool
}


pub open spec fn pool_create_trace_rule(
    before: Seq<ProviderWrite>, create: ProviderWrite, disposition: CreateDisposition, after: Seq<ProviderWrite>,
) -> bool {
    let settled = disposition is Applied || disposition is Refused || disposition is NotSent;
    if settled && before.len() > 0 && before.last() == create {
        after =~= before.drop_last()
    } else {
        after =~= before
    }
}

pub open spec fn pool_write_refusal_rule(
    uid: Option<String>, deleting: bool, held: u64, observed: Option<u64>, result: Option<PoolWriteDecision>,
) -> bool {
    let superseded = observed is Some && held < observed->Some_0;
    match result {
        Some(PoolWriteDecision::RefusedDeleting { pool_uid }) =>
            deleting && pool_uid == uid,
        Some(PoolWriteDecision::RefusedStaleFence { pool_uid, held_fence, observed_fence }) =>
            !deleting && held_fence == held && observed == Some(observed_fence)
                && observed_fence > held && pool_uid == uid,
        None => !deleting && !superseded,
        _ => false,
    }
}

}
