#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("permissions_spec.rs");

/// Rule — A grant must exactly match either the requested permission or the service admin grant.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures permission_result(grants@, requested@, admin@, allowed)))]
pub fn allows_permission(grants: &[String], requested: &str, admin: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= grants.len(),
            forall |i: int| 0 <= i < index ==>
                (#[trigger] grants@[i])@ != requested@ && (grants@[i])@ != admin@,
        decreases grants.len() - index
    ))]
    while index < grants.len() {
        let grant = grants[index].as_str();
        if grant == requested || grant == admin {
            return true;
        }
        index += 1;
    }
    false
}
