verus! {

pub open spec fn diagnostic_guard_query_rule(keys: usize, read: bool) -> bool {
    !read <==> keys == 0
}

pub open spec fn diagnostic_fence_rule(stored: i64, fence: Option<u64>) -> bool {
    match fence {
        Some(fence) => stored >= 0 && fence as int == stored as int,
        None => stored < 0,
    }
}

pub open spec fn diagnostic_guard_route_rule<T>(
    expected: &str,
    observed: Option<Option<(&str, T)>>,
    route: DiagnosticGuardRoute<T>,
) -> bool {
    match route {
        DiagnosticGuardRoute::Refused(outcome) => match observed {
            Some(None) => outcome@ == "guard_mismatch"@,
            Some(Some((claim, _))) => claim@ != expected@ && outcome@ == "guard_mismatch"@,
            None => outcome@ == "guard_missing"@,
        },
        DiagnosticGuardRoute::Describe(guard) => observed matches Some(Some((claim, original)))
            && claim@ == expected@ && guard == original,
    }
}

pub open spec fn diagnostic_origin_label_rule(refill: Option<bool>, label: &str) -> bool {
    &&& (label@ == "prepared_refill"@ <==> refill == Some(true))
    &&& (label@ == "provision_sandbox"@ <==> refill == Some(false))
    &&& (label@ == "unknown"@ <==> refill is None)
}

pub open spec fn diagnostic_status_label_rule(status: Option<OutboxStatus>, label: &str) -> bool {
    match status {
        Some(status) => cma_types::operation_keys::outbox_label(status, label),
        None => label@ == "unknown"@,
    }
}

}
