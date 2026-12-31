verus! {

pub open spec fn turn_timeout_purge_selector_rule(sandbox: &str, selector: PurgeSelector<'_>) -> bool {
    selector.disjunction@ == "$or"@
        && selector.mirrored_field@ == "sandbox_id"@
        && selector.retained_field@ == "record.sandbox_id"@
        && selector.sandbox@ == sandbox@
}

pub open spec fn turn_timeout_purge_row_rule(
    sandbox: &str,
    mirrored: Option<&str>,
    retained: Option<&str>,
    shape: TimeoutShape,
    result: RowDisposition,
) -> bool {
    let bound = mirrored matches Some(top) && retained matches Some(record)
        && top@ == sandbox@ && record@ == sandbox@;
    match result {
        RowDisposition::Allow => bound && shape is Absent,
        RowDisposition::Decode => bound && shape is Present,
        RowDisposition::Refuse => !bound || shape is Invalid,
    }
}

pub open spec fn turn_timeout_purge_decoded_rule(
    sandbox: &str, observed: &str, has_timeout: bool, accepted: bool,
) -> bool {
    accepted == (has_timeout && sandbox@ == observed@)
}

pub open spec fn turn_timeout_purge_settled_rule(
    sandbox: &str, observed: &str, has_timeout: bool, blocks: bool, accepted: bool,
) -> bool {
    if blocks { !accepted }
    else { turn_timeout_purge_decoded_rule(sandbox, observed, has_timeout, accepted) }
}

} // verus!
