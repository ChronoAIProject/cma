verus! {

pub open spec fn rollback_authority_rule(
    stored: StoredAuthority, expected: bool, route: Option<AuthorityRoute>,
) -> bool {
    &&& (route == Some(AuthorityRoute::Compare)) == (stored is Document && expected)
    &&& (route is None) == (stored is Other || (stored is Document) != expected)
}

pub open spec fn detached_rollback_rule(
    authority_matches: bool, request_sent: bool, home: Option<DetachedRollbackHome>, matches: bool,
) -> bool {
    matches == (home matches Some(failed) && {
        &&& authority_matches && failed.receipt_matches
        &&& !(request_sent || failed.released || failed.has_native_pool)
    })
}

pub open spec fn rollback_original_rule(
    original: RollbackOriginal, has_receipt: bool, matches: bool,
) -> bool {
    !matches == ((original is Unproven && !has_receipt)
        || original == RollbackOriginal::Answered { receipt_matches: false })
}

pub open spec fn rollback_reads_original_rule(kind: MajorOpKind, pending: bool, reads: bool) -> bool {
    !reads == (!(kind is ProvisionSandbox) || !pending)
}

pub open spec fn rollback_custody_rule(
    home: Option<StoredHome>, pending: bool, custody: RollbackHomeCustody,
) -> bool {
    &&& (custody is Missing) == (home is None)
    &&& (custody is Bound) == (home matches Some(stored)
        && (stored.released || stored.has_receipt || stored.has_native_pool))
    &&& custody matches RollbackHomeCustody::Unbound { pending: kept } ==> kept == pending
}

pub open spec fn rollback_marker_rule(
    custody: RollbackHomeCustody, marker: RollbackMarker, matches: bool,
) -> bool {
    !matches == match custody {
        RollbackHomeCustody::Bound => false,
        RollbackHomeCustody::Unbound { pending: true } => !(marker is Original),
        _ => !(marker is Missing),
    }
}

} // verus!
