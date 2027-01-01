verus! {

pub open spec fn native_context_state_rule(
    deleting: bool, mode: Option<&str>, ready: bool, result: &str,
) -> bool {
    result@ == if deleting { "terminating"@ } else {
        match mode {
            Some(mode) if mode@ == "Suspended"@ => "suspended"@,
            _ if ready => "running"@,
            _ => "pending"@,
        }
    }
}

pub open spec fn native_context_refresh_rule(
    attempt: usize, elapsed_nanos: u128, result: Option<u64>,
) -> bool {
    result == if attempt < 2 {
        Some(if elapsed_nanos < 30_000_000_000 { 250 } else { 500 })
    } else { None }
}

pub open spec fn native_context_hydration_rule(
    graph_matches: bool, running: bool, container: Option<&str>, restart_count: Option<i32>, result: bool,
) -> bool {
    result <==> graph_matches && running && match (container, restart_count) {
        (Some(container), Some(count)) => container@.len() > 0 && 0 <= count,
        _ => false,
    }
}

pub open spec fn native_context_publication_rule(
    current: Option<(bool, bool)>, unchanged: bool, count: usize, limit: usize,
    result: NativeContextPublication,
) -> bool {
    match result {
        NativeContextPublication::Reuse => current == Some((true, true)),
        NativeContextPublication::Changed => current != Some((true, true)) && !unchanged,
        NativeContextPublication::Publish => unchanged && current != Some((true, true))
            && (current.is_some() || count < limit),
        NativeContextPublication::EvictAndPublish => unchanged && current.is_none() && count >= limit,
    }
}

}
