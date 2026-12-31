verus! {

pub open spec fn claim_field_eq(left: ClaimField, right: ClaimField) -> bool {
    match left {
        ClaimField::Text(left) => match right {
            ClaimField::Text(right) => left@ == right@,
            _ => false,
        },
        _ => left == right,
    }
}

pub open spec fn same_native_claim_fields(left: &[ClaimField], right: &[ClaimField]) -> bool {
    left@.len() == right@.len()
        && forall|i: int| 0 <= i < left@.len() ==> claim_field_eq(#[trigger] left@[i], right@[i])
}

pub open spec fn native_claim_identity(left: &[ClaimField], right: &[ClaimField], result: bool) -> bool {
    result <==> same_native_claim_fields(left, right)
}

pub open spec fn claim_request_agrees(recorded: Option<&[ClaimField<'_>]>, current: &[ClaimField<'_>]) -> bool {
    match recorded {
        None => true,
        Some(recorded) => same_native_claim_fields(recorded, current),
    }
}

pub open spec fn cleanup_refusal(
    recorded: Option<&[ClaimField<'_>]>,
    current: &[ClaimField<'_>],
    members: Seq<NativePoolMember>,
    result: Result<(), CleanupRefusal>,
) -> bool {
    let identity = match recorded {
        None => true,
        Some(fields) => fields@.len() == current@.len()
            && forall|i: int| 0 <= i < fields@.len() ==> claim_field_eq(#[trigger] fields@[i], current@[i]),
    };
    let valid = identity && (recorded is Some || members.len() == 0)
        && members.len() <= 16
        && crate::native_pool::cleanup_labels_prefix(members, members.len() as int);
    &&& (result == Err(CleanupRefusal::InvalidAuthority) <==> !valid)
    &&& (result == Err(CleanupRefusal::RepeatedName) <==> valid && !crate::native_pool::cleanup_names_distinct(members))
    &&& (result is Ok <==> valid && crate::native_pool::cleanup_names_distinct(members))
}

}
