verus! {

pub open spec fn retain_work_step_rule(
    lifecycle: bool, work: Option<WorkFormatFields>, result: bool,
) -> bool {
    result <==> (lifecycle && (work matches Some(fields)
        && !fields.authority_protocol && !fields.historical_step))
}

pub open spec fn acquisition_short_rule(protocol: Option<&str>, result: bool) -> bool {
    result <==> (protocol matches Some(name) && name@ == "renewed_v1"@)
}

}
