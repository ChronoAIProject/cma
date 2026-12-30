verus! {

pub open spec fn lifecycle_collection_result(
    resource: LifecycleResource, names: LifecycleCollections<'_>, result: &str,
) -> bool {
    let chosen = (resource, result@);
    chosen == (LifecycleResource::Sandbox, names.sandbox@)
        || chosen == (LifecycleResource::Workspace, names.workspace@)
        || chosen == (LifecycleResource::Agent, names.agent@)
        || chosen == (LifecycleResource::Outbox, names.outbox@)
}

pub open spec fn lifecycle_resource_identity_result(
    resource_id: &str, member: &str, lease: &ActiveOpLease, result: bool,
) -> bool {
    result <==> resource_id@.len() > 0 && member@ == cma_sandbox_domain::lease::lease_facts(lease).4
}

pub open spec fn lifecycle_resource_live_result(
    lease: &ActiveOpLease, now_ms: i64, result: bool,
) -> bool {
    let terms = cma_sandbox_domain::lease::lease_facts(lease);
    result <==> now_ms < terms.5 && (terms.7 is FencingRollback || now_ms < terms.6)
}

pub open spec fn predecessor_expiry_result(now_ms: i64, result: i64) -> bool {
    &&& (now_ms == i64::MIN ==> result == i64::MIN)
    &&& (now_ms > i64::MIN ==> result as int + 1 == now_ms as int)
}

}
