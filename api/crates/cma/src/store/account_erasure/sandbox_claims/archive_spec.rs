verus! {

pub open spec fn erasure_legacy_lifecycle_rule(has_lifecycle: bool, add: bool) -> bool {
    add != has_lifecycle
}

pub open spec fn erasure_archive_read_rule<E>(result: Result<bool, E>, holds: bool) -> bool {
    !holds <==> result == Ok(false)
}

}
