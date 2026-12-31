#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GuardRoute<'a, G> {
    Refused,
    Provided,
    Read(&'a G),
}

/// Rule — Select the guard read only for a managed credential with retained guard evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_repair_guard_route_rule(managed, guard, result)))]
pub fn launch_repair_guard_route<G>(managed: bool, guard: Option<&G>) -> GuardRoute<'_, G> {
    match (managed, guard) {
        (false, None) => GuardRoute::Provided,
        (true, Some(guard)) => GuardRoute::Read(guard),
        _ => GuardRoute::Refused,
    }
}

/// Rule — Accept only the retained pending-guard status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_repair_guard_status_rule(status, result)))]
pub fn launch_repair_guard_pending(status: Option<&str>) -> bool {
    matches!(status, Some(status) if status == "guard_pending")
}

/// Rule — Return the first missing issued field in retained order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_repair_missing_field_rule(fields, result)))]
pub fn launch_repair_missing_field<T>(fields: &[Option<&T>; 9]) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 9, forall |i: int| 0 <= i < index ==> (#[trigger] fields@[i]) is Some,
        decreases 9 - index
    ))]
    while index < fields.len() {
        if fields[index].is_none() {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Rule — Require every issued value and every cleared field to match the saved repair.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_repair_parent_matches_rule(issued, cleared, result)))]
pub fn launch_repair_parent_matches(issued: [bool; 9], cleared: [bool; 4]) -> bool {
    issued[0]
        && issued[1]
        && issued[2]
        && issued[3]
        && issued[4]
        && issued[5]
        && issued[6]
        && issued[7]
        && issued[8]
        && cleared[0]
        && cleared[1]
        && cleared[2]
        && cleared[3]
}
