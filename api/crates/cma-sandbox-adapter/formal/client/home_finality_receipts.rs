use cma_sandbox_adapter::home_delete_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_home_finality_scope(original: &str, configured: &str) {
    let qualifies = home_finality_scope(original, configured);
    assert(!qualifies == (original@ != configured@)); // checks home_finality_scope_rule with check_home_finality_scope in home_delete_fence_qualifies_the_actual_kubernetes_request
    proof { reveal_strlit("same"); reveal_strlit("foreign"); }
    let same = home_finality_scope("same", "same");
    let foreign = home_finality_scope("same", "foreign");
    assert(same && !foreign);
}

pub fn check_home_delete_authority(original: &str, configured: &str, operation_id: &str) {
    let scope_matches = home_finality_scope(original, configured);
    let operation_is_valid = cma_runtime_wire::provider_finality::identifier(operation_id);
    let allowed = home_delete_authority(original, configured, operation_id);
    assert(allowed == (scope_matches && operation_is_valid)); // checks home_delete_authority_rule with check_home_delete_authority in home_delete_checks_scope_and_operation_before_provider_io
}

pub fn check_home_delete_fence(
    recorded: HomeClaimFields<'_>, observed: HomeClaimFields<'_>,
    deleting: bool, version: Option<&str>,
) {
    let target = home_delete_fence(recorded, observed, deleting, version);
    assert((target is None) == (recorded.native || observed.native || deleting || version is None // checks home_delete_fence_rule with check_home_delete_fence in home_delete_fence_qualifies_the_actual_kubernetes_request
        || (version is Some && version->Some_0@.len() == 0)
        || recorded.volume_id@ != observed.volume_id@
        || recorded.request_digest@ != observed.request_digest@
        || recorded.reference@ != observed.reference@
        || recorded.generation@ != observed.generation@)
        && (target is Some ==> target->Some_0.reference == recorded.reference
            && target->Some_0.uid == recorded.generation
            && version == Some(target->Some_0.resource_version)));
    proof {
        reveal_strlit("home"); reveal_strlit("digest"); reveal_strlit("pvc");
        reveal_strlit("uid"); reveal_strlit("changed"); reveal_strlit("01"); reveal_strlit("");
    }
    let current = HomeClaimFields { volume_id: "home", request_digest: "digest",
        reference: "pvc", generation: "uid", native: false };
    let foreign = HomeClaimFields { generation: "changed", ..current };
    let valid = home_delete_fence(current, current, false, Some("01"));
    let wrong = home_delete_fence(current, foreign, false, Some("01"));
    let released = home_delete_fence(current, current, true, Some("01"));
    let native = home_delete_fence(HomeClaimFields { native: true, ..current }, current, false, Some("01"));
    let missing = home_delete_fence(current, current, false, None);
    let empty = home_delete_fence(current, current, false, Some(""));
    assert(valid is Some && valid->Some_0.uid == "uid" && valid->Some_0.resource_version == "01"
        && wrong is None && released is None && native is None && missing is None && empty is None);
}

pub fn check_home_claim_absence(observed: Result<Option<u32>, u16>) {
    let result = home_claim_absence(observed);
    assert((result == Ok(true)) == (observed == Ok(None)) // checks home_claim_absence_rule with check_home_claim_absence in home_delete_fence_qualifies_the_actual_kubernetes_request
        && ((result == Ok(false)) == (observed is Ok && observed->Ok_0 is Some))
        && (observed is Err ==> result == Err(observed->Err_0)));
    let absent = home_claim_absence(Ok::<_, u16>(None::<u32>));
    let present = home_claim_absence(Ok::<_, u16>(Some(19u32)));
    let failed = home_claim_absence(Err::<Option<u32>, u16>(503));
    assert(absent == Ok(true) && present == Ok(false) && failed == Err(503));
}

}
