use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn report_view_pointer_rule(pointer: ViewPointer<'_>, version: i64, expected_kind: &str, principal: &str, admin: bool, accepted: bool) -> bool {
    let has_scope = pointer.principal matches Some(subject) && subject.spec_bytes() == principal.spec_bytes();
    let is_retained = pointer.kind matches Some(kind) && kind.spec_bytes() == expected_kind.spec_bytes();
    accepted <==> has_scope && is_retained && pointer.admin == Some(admin) && pointer.version == Some(version)
}

pub open spec fn report_view_capacity_rule(kind: ViewCapacity, global: u64, tenant: u64, accepted: bool) -> bool {
    let (global_limit, tenant_limit): (int, int) = if kind is Pointers { (64, 8) } else { (512, 64) };
    accepted <==> global < global_limit && tenant < tenant_limit
}

pub open spec fn report_reservation_room_rule(held: i64, cap: i64, requested: i64, accepted: bool) -> bool {
    accepted <==> held as int + requested as int <= cap
}

pub open spec fn report_view_revision_rule(previous: Option<i64>, result: Option<i64>) -> bool {
    match result {
        None => previous == Some(i64::MAX),
        Some(revision) => match previous {
            None => revision == 1,
            Some(previous) => revision as int == previous as int + 1,
        },
    }
}

}
