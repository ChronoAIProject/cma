verus! {

pub open spec fn discovery_minute_rule(timestamp: u64, result: Option<u64>) -> bool {
    match result {
        Some(minute) => {
            &&& timestamp as int + 59 <= u64::MAX
            &&& minute % 60 == 0
            &&& timestamp <= minute
            &&& (minute as int) < timestamp as int + 60
        },
        None => timestamp as int + 59 > u64::MAX,
    }
}

pub open spec fn discovery_authority_rule(
    namespace: &str, issuer: &str, expected_namespace: &str, expected_issuer: &str,
    first_minute: u64, matches: bool,
) -> bool {
    matches <==> namespace@ == expected_namespace@ && issuer@ == expected_issuer@ && first_minute % 60 == 0
}

pub open spec fn discovery_issuer_rule(expected: &str, retained: &str, matches: bool) -> bool {
    matches <==> expected@ == retained@
}

pub open spec fn discovery_start_rule(authority_start: u64, rounded_source_start: u64, start: u64) -> bool {
    start >= authority_start && start >= rounded_source_start && (start == authority_start || start == rounded_source_start)
}

pub open spec fn discovery_action_rule(
    present: bool, authority_start: u64, source_start: u64, result: Option<DiscoveryAction>,
) -> bool {
    match result {
        Some(DiscoveryAction::Present) => present,
        Some(DiscoveryAction::Create { minute, writes }) => {
            &&& !present
            &&& exists |rounded: u64| #[trigger] discovery_minute_rule(source_start, Some(rounded))
                && discovery_start_rule(authority_start, rounded, minute)
            &&& writes@[0] is Stream
            &&& writes@[1] is DeliveryIndex
        },
        None => !present && source_start as int + 59 > u64::MAX,
    }
}

pub open spec fn discovery_resume_rule(count: usize, previous: Option<String>, result: Option<String>) -> bool {
    &&& count < 32 ==> result.is_none()
    &&& count >= 32 ==> result == previous
}

pub open spec fn measured_schedule_cursor_rule(keys: Seq<String>, result: Option<&str>) -> bool {
    match result {
        None => keys.len() == 0,
        Some(last) => keys.len() > 0 && last@ == keys[keys.len() - 1]@,
    }
}

}
