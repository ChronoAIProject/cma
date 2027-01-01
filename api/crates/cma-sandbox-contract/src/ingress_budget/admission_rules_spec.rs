verus! {

pub open spec fn ingress_policy_root_rule(
    class_scoped: bool, attached: bool, bound_bytes: usize, root_bytes: usize, result: bool,
) -> bool {
    result <==> (!class_scoped && !attached && bound_bytes == root_bytes)
}

pub open spec fn attachment_admission_rule(
    maximum: Option<usize>, attached: bool, result: AttachmentAdmission,
) -> bool {
    match maximum {
        None => result == AttachmentAdmission::Unconfigured,
        Some(limit) => {
            if attached { result == AttachmentAdmission::Attached }
            else { result == AttachmentAdmission::Acquire(limit) }
        },
    }
}

pub open spec fn attachment_slot_rule(
    active: usize, maximum: usize, result: Option<usize>,
) -> bool {
    let next = active as int + 1;
    if next <= maximum as int {
        result matches Some(count) && count as int == next
    } else {
        result is None
    }
}

}
