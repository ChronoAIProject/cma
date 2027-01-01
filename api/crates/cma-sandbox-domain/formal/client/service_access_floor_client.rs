use cma_sandbox_domain::credential::service_access_floor;
use vstd::prelude::*;

verus! {

pub fn check_service_access_floor(scope: Option<u64>, newest: Option<u64>) {
    let revised = service_access_floor(Some(0), Some(5));
    let additive = service_access_floor(None, Some(5));
    let original = service_access_floor(None, None);
    assert(revised == 0 && additive == 5 && original == 0); // checks service_access_floor_rule with service_access_floor_client::check_service_access_floor in service_access_successor::ordinary_save_preserves_ordered_service_authority
    let actual = service_access_floor(scope, newest);
    match (scope, newest) {
        (Some(value), _) | (None, Some(value)) => assert(actual == value),
        (None, None) => assert(actual == 0),
    }
}

}
