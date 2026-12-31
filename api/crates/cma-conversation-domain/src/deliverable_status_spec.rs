verus! {

pub open spec fn deliverable_status_wire_result(status: DeliverableStatus, wire: (u32, &'static str)) -> bool {
    let labels = seq!["ready"@, "unchecked"@, "changed"@, "version_changed"@,
        "missing"@, "denied"@, "not_ready"@, "too_large"@, "unavailable"@];
    &&& wire.0 < 9
    &&& (wire.0 == 0) == (status is Ready)
    &&& (wire.0 == 1) == (status is Unchecked)
    &&& (wire.0 == 2) == (status is Changed)
    &&& (wire.0 == 3) == (status is VersionChanged)
    &&& (wire.0 == 4) == (status is Missing)
    &&& (wire.0 == 5) == (status is Denied)
    &&& (wire.0 == 6) == (status is NotReady)
    &&& (wire.0 == 7) == (status is TooLarge)
    &&& (wire.0 == 8) == (status is Unavailable)
    &&& wire.1@ == labels[wire.0 as int]
}

}
