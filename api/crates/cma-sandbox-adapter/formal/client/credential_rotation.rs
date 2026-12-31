use cma_sandbox_adapter::credential_rotation_policy::{
    credential_receipt_disposition, credential_route_allowed, credential_route_to_inspect,
};
use vstd::prelude::*;

verus! {

pub fn check_credential_inspection(route: &Option<u8>) {
    let inspection = credential_route_to_inspect(route);
    assert({ // checks credential_inspection_rule with check_credential_inspection in credential_rotation::credential_rotation_keeps_effect_order_and_refusals
        &&& (inspection is None) == (route is None)
        &&& inspection is Some ==> *inspection->Some_0 == route->Some_0
    });
    let absent: Option<u8> = None;
    let supplied = Some(0u8);
    let skip = credential_route_to_inspect(&absent);
    let inspect = credential_route_to_inspect(&supplied);
    assert(skip is None && inspect is Some && *inspect->Some_0 == 0);
}

pub fn check_credential_route(scoped: bool, exact_route: bool, repository_scope: bool) {
    let allowed = credential_route_allowed(scoped, exact_route, repository_scope);
    assert(!allowed == (!exact_route || (scoped && !repository_scope))); // checks credential_route_rule with check_credential_route in credential_rotation::credential_rotation_keeps_effect_order_and_refusals
    let unavailable = credential_route_allowed(false, false, true);
    let unrestricted = credential_route_allowed(false, true, false);
    let denied = credential_route_allowed(true, true, false);
    let scoped_allowed = credential_route_allowed(true, true, true);
    assert(!unavailable && unrestricted && !denied && scoped_allowed);
}

pub fn check_credential_receipt(expected: (u64, &str), observed: (u64, &str), installed: bool) {
    let result = credential_receipt_disposition(expected, observed, installed);
    assert({ // checks credential_receipt_rule with check_credential_receipt in credential_rotation::credential_rotation_keeps_effect_order_and_refusals
        &&& (result is AuthorityMismatch) == (expected.0 != observed.0 || expected.1@ != observed.1@)
        &&& (result is Installed) == (expected.0 == observed.0 && expected.1@ == observed.1@ && installed)
    });
    let stale = credential_receipt_disposition((4, "op"), (3, "op"), false);
    let missing = credential_receipt_disposition((4, "op"), (4, "op"), false);
    let accepted = credential_receipt_disposition((4, "op"), (4, "op"), true);
    assert(stale is AuthorityMismatch && missing is NotInstalled && accepted is Installed);
}

}
