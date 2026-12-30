use cma_operation_runner::agent_ownership::membership_lifecycle::{
    lifecycle_collection, lifecycle_resource_identity, lifecycle_resource_live,
    predecessor_expiry_ms, LifecycleCollections,
};

verus! {

pub fn check_lifecycle_collection() {
    let names = LifecycleCollections {
        sandbox: "sandboxes", workspace: "workspaces", agent: "agents", outbox: "outbox_debts",
    };
    let agent = lifecycle_collection(LifecycleResource::Agent, names);
    assert(agent@ == "agents"@); // checks lifecycle_collection_result with check_lifecycle_collection in membership_lifecycle::lifecycle_collections_are_selected_by_resource
    let workspace = lifecycle_collection(LifecycleResource::Workspace, names);
    assert(workspace@ == "workspaces"@);
}

pub fn check_lifecycle_resource_identity(lease: &ActiveOpLease)
    requires lease_facts(lease).4 == "member"@,
{
    let unnamed = lifecycle_resource_identity("", "member", lease);
    assert(!unnamed); // checks lifecycle_resource_identity_result with check_lifecycle_resource_identity in membership_lifecycle::lifecycle_assembly_refuses_ambiguous_claims_and_keeps_rollback
    let correct = lifecycle_resource_identity("agent", "member", lease);
    assert(correct);
}

pub fn check_lifecycle_resource_live(lease: &ActiveOpLease)
    requires lease_facts(lease).5 == 5_000, lease_facts(lease).6 == 3_000,
        lease_facts(lease).7 is Executing,
{
    let equality = lifecycle_resource_live(lease, 3_000);
    assert(!equality); // checks lifecycle_resource_live_result with check_lifecycle_resource_live in membership_lifecycle::lifecycle_assembly_refuses_ambiguous_claims_and_keeps_rollback
    let live = lifecycle_resource_live(lease, 2_999);
    assert(live);
    let expired = lifecycle_resource_live(lease, 5_000);
    assert(!expired);
}

pub fn check_predecessor_expiry() {
    let expiry = predecessor_expiry_ms(i64::MIN + 1);
    assert(expiry == i64::MIN); // checks predecessor_expiry_result with check_predecessor_expiry in membership_lifecycle::prior_incarnation_write_has_the_exact_target_and_expiry
    let floor = predecessor_expiry_ms(i64::MIN);
    assert(floor == i64::MIN);
    let elapsed = predecessor_expiry_ms(42);
    assert(elapsed == 41);
}

}
