use cma_sandbox_adapter::permanent_custody::permission_policy::custody_permissions_allowed;
use vstd::prelude::*;

verus! {

pub fn check_custody_permissions(
    count: usize, first: Option<&str>, second: Option<&str>, writer: bool,
) {
    proof {
        reveal_strlit("storage.buckets.get");
        reveal_strlit("storage.objects.create");
        reveal_strlit("storage.objects.get");
    }
    let allowed = custody_permissions_allowed(count, first, second, writer);
    let ghost pair = match (first, second) {
        (Some(left), Some(right)) => {
            let writer_pair = (left@ == "storage.buckets.get"@ && right@ == "storage.objects.create"@)
                || (right@ == "storage.buckets.get"@ && left@ == "storage.objects.create"@);
            let reader_pair = (left@ == "storage.buckets.get"@ && right@ == "storage.objects.get"@)
                || (right@ == "storage.buckets.get"@ && left@ == "storage.objects.get"@);
            (writer && writer_pair) || (!writer && reader_pair)
        },
        _ => false,
    };
    assert(allowed == (pair && count == 2)); // checks custody_permissions_rule with check_custody_permissions in permanent_custody::custody_permissions_require_the_exact_role_pair
    let bucket = Some("storage.buckets.get");
    let create = Some("storage.objects.create");
    let get = Some("storage.objects.get");
    let writer = custody_permissions_allowed(2, bucket, create, true);
    let reader = custody_permissions_allowed(2, get, bucket, false);
    let wrong_role = custody_permissions_allowed(2, bucket, create, false);
    let duplicate = custody_permissions_allowed(2, bucket, bucket, true);
    let extra = custody_permissions_allowed(3, bucket, get, false);
    assert(writer && reader && !wrong_role && !duplicate && !extra);
}

}
