use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn same_predecessor(stored: Predecessor<'_>, captured: Predecessor<'_>) -> bool {
    match (stored, captured) {
        (Predecessor::Absent, Predecessor::Absent) => true,
        (Predecessor::Tagged(left_family, left_tag, left), Predecessor::Tagged(right_family, right_tag, right)) =>
            left_family == right_family && left_tag == right_tag && left@ == right@,
        _ => false,
    }
}

pub open spec fn active_certificate_head_readback_rule(
    certificate_agent: &str, stored: HeadReadback<'_>, captured: HeadReadback<'_>, result: (bool, bool),
) -> bool {
    &&& result.0 == (certificate_agent@ == captured.owner@ && stored.incarnation@ == captured.incarnation@)
    &&& result.1 == (
        stored.owner@ == captured.owner@
        && stored.incarnation@ == captured.incarnation@
        && stored.evidence_generation@ == captured.evidence_generation@
        && stored.migration_id@ == captured.migration_id@
        && stored.required_reader@ == captured.required_reader@
        && stored.coordinates@ == captured.coordinates@
        && same_predecessor(stored.predecessor, captured.predecessor)
    )
}

pub open spec fn active_certificate_predecessor_rule(
    observed: Option<(bool, bool, u8, &[u8])>, result: Predecessor<'_>,
) -> bool {
    match (observed, result) {
        (None, Predecessor::Absent) => true,
        (Some((user_defined, reserved, code, bytes)), Predecessor::Tagged(family, tag, retained)) =>
            family as int == (if user_defined { 1int } else { 0 }) + (if reserved { 2int } else { 0 })
            && tag == code && retained@ == bytes@,
        _ => false,
    }
}

}
