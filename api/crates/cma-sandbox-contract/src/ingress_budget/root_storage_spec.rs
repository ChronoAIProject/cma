verus! {

pub closed spec fn ingress_root_storage_bytes(root: &Bootstrap) -> usize {
    root.bytes
}

pub open spec fn ingress_root_storage_rule(
    semaphore_bytes: usize,
    policy_bytes: usize,
    lock_bytes: usize,
    result: Option<Bootstrap>,
) -> bool {
    let total = semaphore_bytes as int + policy_bytes as int + lock_bytes as int;
    if total <= usize::MAX as int {
        result matches Some(root) && ingress_root_storage_bytes(&root) as int == total
    } else {
        result is None
    }
}

}
