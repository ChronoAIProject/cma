use cma_operation_runner::agent_ownership::membership_lifecycle::{
    lifecycle_collection, lifecycle_renewal_admission, lifecycle_renewal_lease,
    lifecycle_resource_identity, lifecycle_resource_live, predecessor_expiry_ms,
    LifecycleCollections, LifecycleRenewalLease,
};

verus! {

pub fn check_lifecycle_renewal_admission(valid: bool, inserted: Option<bool>, live: Option<bool>) {
    let duplicate = lifecycle_renewal_admission(true, Some(false), Some(false));
    let expired = lifecycle_renewal_admission(true, Some(true), Some(false));
    let unique = lifecycle_renewal_admission(true, Some(true), Some(true));
    assert(duplicate is Reject && expired is SkipExpired && unique is Renew); // checks lifecycle_renewal_admission_result with check_lifecycle_renewal_admission in membership_lifecycle::lifecycle_assembly_refuses_ambiguous_claims_and_keeps_rollback
    let actual = lifecycle_renewal_admission(valid, inserted, live);
    assert(actual is IndexClaim <==> valid && inserted is None);
}

pub fn check_lifecycle_renewal_lease<Lease>(original: &Lease, renewed: Option<Lease>) {
    let original_lease = 7u8;
    let retained = lifecycle_renewal_lease(&original_lease, None);
    let replaced = lifecycle_renewal_lease(&original_lease, Some(8));
    assert((retained matches LifecycleRenewalLease::Original(lease) && *lease == 7u8) && (replaced matches LifecycleRenewalLease::Renewed(8u8))); // checks lifecycle_renewal_lease_result with check_lifecycle_renewal_lease in membership_lifecycle::lifecycle_assembly_refuses_ambiguous_claims_and_keeps_rollback
    let ghost observed = renewed;
    let actual = lifecycle_renewal_lease(original, renewed);
    assert(actual matches LifecycleRenewalLease::Renewed(lease) ==> observed == Some(lease));
}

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
    proof { reveal_strlit(""); reveal_strlit("agent"); }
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
