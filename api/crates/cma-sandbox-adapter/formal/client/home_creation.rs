use cma_sandbox_adapter::home_creation_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_home_recovered_claim(deleting: bool) {
    let allowed = home_recovered_claim_allowed(deleting);
    assert(allowed != deleting); // checks home_recovered_claim_rule with check_home_recovered_claim in home_creation_effect_routes_preserve_evidence
    let ordinary = home_recovered_claim_allowed(false);
    let pending = home_recovered_claim_allowed(true);
    assert(ordinary && !pending);
}

pub fn check_home_post_dispatch(prepared: Option<u32>) {
    let dispatch = home_post_dispatch(prepared);
    assert((dispatch is Ordinary) == (prepared is None) // checks home_post_dispatch_rule with check_home_post_dispatch in home_creation_effect_routes_preserve_evidence
        && (prepared is Some ==> dispatch == HomePostDispatch::Prepared(prepared->Some_0)));
    let direct = home_post_dispatch(Some(7u32));
    let ordinary = home_post_dispatch(None::<u32>);
    assert(direct == HomePostDispatch::Prepared(7u32) && ordinary is Ordinary);
}

pub fn check_home_claim_route(existing: Option<u32>, require_ack: bool) {
    let route = home_claim_route(existing, require_ack);
    assert((route is Create) == (existing is None) // checks home_claim_route_rule with check_home_claim_route in home_creation_effect_routes_preserve_evidence
        && (route is AlreadyPresent) == (require_ack && existing is Some)
        && (!require_ack && existing is Some ==> route == HomeClaimRoute::Recover(existing->Some_0)));
    let fresh = home_claim_route(None::<u32>, true);
    let recovered = home_claim_route(Some(11u32), false);
    let existing = home_claim_route(Some(11u32), true);
    assert(fresh is Create && recovered == HomeClaimRoute::Recover(11u32) && existing is AlreadyPresent);
}

pub fn check_home_post_route(response: Result<u32, u16>, require_ack: bool) {
    let route = home_post_route(response, require_ack);
    assert((response is Ok ==> route == HomePostRoute::Acknowledged(response->Ok_0)) // checks home_post_route_rule with check_home_post_route in home_creation_effect_routes_preserve_evidence
        && (response is Err && require_ack ==> route == HomePostRoute::Rejected(response->Err_0))
        && (response is Err && !require_ack ==> route == HomePostRoute::CheckForRecovery(response->Err_0)));
    let accepted = home_post_route(Ok::<u32, u16>(11), true);
    let uncertain = home_post_route(Err::<u32, u16>(409), false);
    let refused = home_post_route(Err::<u32, u16>(503), true);
    assert(accepted == HomePostRoute::Acknowledged(11u32)
        && uncertain == HomePostRoute::CheckForRecovery(409u16) && refused == HomePostRoute::Rejected(503u16));
}

pub fn check_home_recovery_result(observed: Result<Option<u32>, u16>, post_error: u16) {
    let route = home_recovery_result(observed, post_error);
    assert((observed is Err ==> route == HomeRecovery::ReadFailed(observed->Err_0)) // checks home_recovery_result_rule with check_home_recovery_result in home_creation_effect_routes_preserve_evidence
        && (observed == Ok(None) ==> route == HomeRecovery::PostFailed(post_error))
        && (observed is Ok && observed->Ok_0 is Some
            ==> route == HomeRecovery::Existing(observed->Ok_0->Some_0)));
    let recovered = home_recovery_result(Ok::<_, u16>(Some(11u32)), 403u16);
    let missing = home_recovery_result(Ok::<_, u16>(None::<u32>), 403u16);
    let refused = home_recovery_result(Err::<Option<u32>, _>(401u16), 403u16);
    assert(recovered == HomeRecovery::Existing(11u32)
        && missing == HomeRecovery::PostFailed(403u16) && refused == HomeRecovery::ReadFailed(401u16));
}

pub fn check_home_receipt_route(
    deleting: bool, operation: Option<&str>, written: Option<&str>, read: Option<&str>,
    revision: Option<&str>,
) {
    let route = home_receipt_route(deleting, operation, written, read, revision);
    let ghost markers_diverge = (written is Some) != (read is Some)
        || (written is Some && read is Some && written->Some_0@ != read->Some_0@);
    assert((route is None) == (deleting || (operation is Some && (markers_diverge || revision is None))) // checks home_receipt_route_rule with check_home_receipt_route in home_creation_effect_routes_preserve_evidence
        && (!deleting && operation is None ==> route == Some(HomeReceiptRoute::WithoutReceipt))
        && (!deleting && operation is Some && revision is Some && !markers_diverge ==>
            route == Some(HomeReceiptRoute::WithReceipt {
                operation: operation->Some_0, version: revision->Some_0,
            })));
    proof { reveal_strlit("op"); reveal_strlit("same"); reveal_strlit("other"); reveal_strlit(""); }
    let accepted = home_receipt_route(false, Some("op"), Some("same"), Some("same"), Some(""));
    let foreign = home_receipt_route(false, Some("op"), Some("same"), Some("other"), Some(""));
    let missing = home_receipt_route(false, Some("op"), Some("same"), Some("same"), None);
    let ordinary = home_receipt_route(false, None, Some("same"), Some("other"), None);
    let deleting = home_receipt_route(true, None, None, None, None);
    assert(accepted == Some(HomeReceiptRoute::WithReceipt { operation: "op", version: "" })
        && foreign is None && missing is None && deleting is None && ordinary == Some(HomeReceiptRoute::WithoutReceipt));
}

}
