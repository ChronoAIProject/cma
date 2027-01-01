verus! {
pub open spec fn retired_purge_time_rule(
    publication: RetirementPublication,
    purge: &Option<String>,
) -> bool {
    &&& (purge.is_some() <==> publication is Retired)
    &&& (publication matches RetirementPublication::Retired { purge_after } ==> *purge == Some(purge_after))
}

pub open spec fn retirement_identity_field_rule(bytes: usize, trimmed: bool, control: bool, result: bool) -> bool {
    result == (1 <= bytes <= 512 && trimmed && !control)
}
pub open spec fn retirement_request_allowed_rule(now_ms: i64, sandbox: bool, owner: bool, operation: bool, member: bool, result: bool) -> bool {
    result == (now_ms >= 0 && sandbox && owner && operation && member)
}
pub open spec fn terminal_work_fence_rule(retained: u64, held: u64, result: Option<u64>) -> bool {
    match result {
        Some(fence) => fence as int > retained as int && fence as int > held as int
            && (fence as int == retained as int + 1 || fence as int == held as int + 1),
        None => retained == u64::MAX || held == u64::MAX,
    }
}
}
