use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn rebuild_minute_rule(valid_source: bool, stored: i64, result: Result<u64, RebuildCoordinateError>) -> bool {
    let supported = valid_source && stored % 60 == 0;
    match result {
        Ok(minute) => stored >= 0 && supported && minute as int == stored as int,
        Err(error) => match error {
            RebuildCoordinateError::NegativeMinute => stored < 0,
            RebuildCoordinateError::InvalidScope => stored >= 0 && !supported,
        },
    }
}

pub open spec fn rebuild_head_rule(exact: bool, same_fact: bool, queued: u64, current: u64, allowed: bool) -> bool {
    &&& (exact ==> allowed)
    &&& (!exact ==> (allowed <==> same_fact && queued < current))
}

pub open spec fn rebuild_manifest_rule(version: u8, held: bool, frozen: bool, current: RebuildScope<'_>, retained: RebuildScope<'_>, resource: bool, allowed: bool) -> bool {
    let same_minute = current.minute == retained.minute && current.stream.spec_bytes() == retained.stream.spec_bytes();
    let same_source = current.source.spec_bytes() == retained.source.spec_bytes() && current.epoch.spec_bytes() == retained.epoch.spec_bytes();
    let same_account = current.owner.spec_bytes() == retained.owner.spec_bytes() && current.namespace.spec_bytes() == retained.namespace.spec_bytes();
    allowed <==> version == 1 && !held && frozen && same_minute && same_source && same_account && resource
}

pub open spec fn rebuild_delay_rule(outcome: MinuteOutcome, delay: Option<i64>) -> bool {
    &&& (outcome is Retry ==> (delay matches Some(millis) && millis as int == 60 * 1000))
    &&& (!(outcome is Retry) ==> delay.is_none())
}

}
