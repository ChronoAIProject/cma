verus! {

pub open spec fn write_label_rule(write: ProviderWrite, result: &str) -> bool {
    result@ == match write {
        ProviderWrite::NetworkPolicyCreate => "networkpolicy_create"@,
        ProviderWrite::TemplateCreate => "template_create"@,
        ProviderWrite::PoolCreate => "pool_create"@,
        ProviderWrite::PoolPatch => "pool_patch"@,
    }
}

pub open spec fn pool_write_refusal_rule(
    uid: Option<String>,
    deleting: bool,
    held: u64,
    observed: Option<u64>,
    result: Option<PoolWriteDecision>,
) -> bool {
    let stale = observed.is_some() && observed->Some_0 > held;
    match result {
        Some(PoolWriteDecision::RefusedDeleting { pool_uid }) => deleting && pool_uid == uid,
        Some(PoolWriteDecision::RefusedStaleFence { pool_uid, held_fence, observed_fence }) =>
            !deleting && stale && pool_uid == uid && held_fence == held && observed == Some(observed_fence),
        None => !deleting && !stale,
        _ => false,
    }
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

pub open spec fn pool_create_reply_rule(
    before: &PoolReconcileTrace, create: ProviderWrite, reply: PoolCreateReply, after: &PoolReconcileTrace,
) -> bool {
    let pending = before.creates_unanswered@;
    let definitive = match reply {
        PoolCreateReply::Success => true,
        PoolCreateReply::Status(code) => 400 <= code < 500 && code != 408,
        PoolCreateReply::NoAnswer => false,
    };
    let settles_tail = definitive && pending.len() > 0 && pending.last() == create;
    &&& after.writes_attempted@ == before.writes_attempted@
    &&& after.pool == before.pool
    &&& after.creates_unanswered@ == (if settles_tail { pending.drop_last() } else { pending })
}

}
