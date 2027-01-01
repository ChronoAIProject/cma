use cma_sandbox_ops::agent_worker::connection_custody_rules::{connection_custody_route, ConnectionCustody};
use vstd::prelude::*;

verus! {

pub fn check_connection_custody_rule() {
    let skipped = connection_custody_route(true, Some(41u64), Some(false));
    let foreign = connection_custody_route(false, Some(41u64), Some(false));
    let unread = connection_custody_route::<u64>(false, None, None);
    let parked = connection_custody_route::<u64>(false, None, Some(true));
    let unparked = connection_custody_route::<u64>(false, None, Some(false));
    let ghost exact = skipped is Skip && foreign == ConnectionCustody::Foreign(41u64)
        && unread is ReadPark && parked is Parked && unparked is Acquire;
    assert(exact); // checks connection_custody_rule with check_connection_custody_rule in retained_connection::connection_custody_keeps_original_before_park
}

}
