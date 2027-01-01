#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("permission_policy_spec.rs");

// Cloud Storage IAM permissions: https://docs.cloud.google.com/storage/docs/access-control/iam-permissions
// Rule — Require precisely bucket read and the selected object permission, in either order.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures custody_permissions_rule(count, first, second, writer, allowed)))]
pub fn custody_permissions_allowed(
    count: usize,
    first: Option<&str>,
    second: Option<&str>,
    writer: bool,
) -> bool {
    if count != 2 {
        return false;
    }
    let (Some(first), Some(second)) = (first, second) else {
        return false;
    };
    let object = if writer {
        "storage.objects.create"
    } else {
        "storage.objects.get"
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("storage.buckets.get");
        reveal_strlit("storage.objects.create");
        reveal_strlit("storage.objects.get");
    }
    (first == "storage.buckets.get" && second == object)
        || (first == object && second == "storage.buckets.get")
}
