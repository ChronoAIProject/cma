use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn seal_metadata_point_rule(expected: SealScope<'_>, stored: SealScope<'_>, result: bool) -> bool {
    result == ((expected.agent@, expected.incarnation@, expected.ordinal)
        == (stored.agent@, stored.incarnation@, stored.ordinal))
}

pub open spec fn seal_metadata_containing_rule(
    active: SealScope<'_>, observed: SealScope<'_>, first: i64, last: i64, sequence: i64,
    result: Option<SealNeighbors>,
) -> bool {
    let fits = (active.agent@, active.incarnation@) == (observed.agent@, observed.incarnation@)
        && first <= sequence <= last && observed.ordinal < active.ordinal;
    match result {
        None => !fits,
        Some(neighbors) => {
            &&& fits
            &&& match neighbors.previous {
                None => observed.ordinal <= 0,
                Some(previous) => observed.ordinal > 0 && previous as int + 1 == observed.ordinal as int,
            }
            &&& match neighbors.next_seal {
                None => observed.ordinal as int + 1 == active.ordinal as int,
                Some(next) => next as int == observed.ordinal as int + 1 && next < active.ordinal,
            }
        }
    }
}

}
