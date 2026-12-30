verus! {

pub open spec fn approval_expiry_result(expiry: u64, now: u64, expired: bool) -> bool {
    expired == (now > expiry)
}


pub open spec fn renewal_allowed(
    approval: i64,
    present: bool,
    disabled_through: Option<i64>,
    grant: Option<u64>,
    allowed: bool,
) -> bool {
    allowed == (present && 0 < approval
        && (forall |disabled: i64| disabled_through == Some(disabled) ==> disabled < approval)
        && (exists |start: u64| grant == Some(start) && start <= approval))
}

}

verus! {

pub open spec fn service_is_covered(service: String, grant: Seq<String>) -> bool {
    exists |i: int| 0 <= i < grant.len() && (#[trigger] grant[i])@ == service@
}

pub open spec fn covered_prefix(required: Seq<String>, grant: Seq<String>, len: int) -> bool {
    forall |i: int| 0 <= i < len ==> service_is_covered(#[trigger] required[i], grant)
}

pub open spec fn renewal_scope_coverage(
    all_services: bool,
    required: Seq<String>,
    allowed: Seq<String>,
    covers: bool,
) -> bool {
    covers == (all_services || covered_prefix(required, allowed, required.len() as int))
}

}
