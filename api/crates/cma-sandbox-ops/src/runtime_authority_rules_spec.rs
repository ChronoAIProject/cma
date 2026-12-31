verus! {

pub open spec fn authority_field_eq(left: AuthorityField, right: AuthorityField) -> bool {
    match left {
        AuthorityField::Text(left) => match right {
            AuthorityField::Text(right) => left@ == right@,
            _ => false,
        },
        _ => left == right,
    }
}

pub open spec fn same_runtime_authority_fields(left: &[AuthorityField], right: &[AuthorityField]) -> bool {
    left@.len() == right@.len()
        && forall|i: int| 0 <= i < left@.len() ==> authority_field_eq(#[trigger] left@[i], right@[i])
}

pub open spec fn runtime_authority_fields_rule(left: &[AuthorityField], right: &[AuthorityField], result: bool) -> bool {
    result <==> same_runtime_authority_fields(left, right)
}

pub open spec fn startup_binding_authority_rule(
    original: StartupBindingAuthority, observed: StartupBindingAuthority, same: bool,
) -> bool {
    same <==> (
        crate::rules::binding_option_eq(original.runtime, observed.runtime)
        && crate::rules::binding_option_eq(original.suspended, observed.suspended)
        && same_runtime_authority_fields(original.home, observed.home)
    )
}

pub open spec fn exact_hydration_authority_rule(current: RuntimeAuthority, expected: RuntimeAuthority, result: bool) -> bool {
    result <==> (
        current.status@ == "active"@ && expected.status@ == "active"@
        && current.owner@ == expected.owner@
        && crate::rules::binding_option_eq(current.runtime, expected.runtime)
        && same_runtime_authority_fields(current.home, expected.home)
        && current.high_water == expected.high_water
    )
}

pub open spec fn exact_reserved_recovery_rule(
    current: &[AuthorityField], original: &[AuthorityField], target: Option<&str>, retained: &str, result: bool,
) -> bool {
    result <==> (
        same_runtime_authority_fields(current, original)
        && match target { Some(target) => target@ == retained@, None => true }
    )
}

}
