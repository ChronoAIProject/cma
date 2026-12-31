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

}
