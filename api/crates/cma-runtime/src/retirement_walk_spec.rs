
verus! {

pub open spec fn following_table_rule(kind: Kind, result: Option<Kind>) -> bool {
    (result is None <==> kind is Processes)
        && (result is Some ==> (!(result->Some_0 is Operations)
            && (result->Some_0 is Authority <==> kind is Operations)
            && (result->Some_0 is Cleanup <==> kind is Authority)
            && (result->Some_0 is Scopes <==> kind is Cleanup)
            && (result->Some_0 is Processes <==> kind is Scopes)))
}

pub open spec fn finish_inventory_rule(kind: Kind, more: bool, result: bool) -> bool {
    result <==> (kind is Processes && !more)
}

pub open spec fn initial_scope_rule(length: usize, result: bool) -> bool {
    result <==> (length < 1)
}

pub open spec fn scope_only_rule(kind: Kind, result: bool) -> bool {
    result <==> (kind is Scopes)
}

pub open spec fn authority_present_rule(count: usize, result: bool) -> bool {
    result <==> (count > 0)
}

pub open spec fn operation_width_rule(scope: usize, key: usize, identity: usize, record: usize, result: usize) -> bool {
    result == if scope as int + key + identity + record + 9 <= usize::MAX { scope as int + key + identity + record + 9 } else { usize::MAX as int }
}

pub open spec fn authority_width_rule(scope: usize, key: usize, high: usize, present: usize, first: usize, last: usize, result: usize) -> bool {
    result == if scope as int + key + high + present + first + last <= usize::MAX { scope as int + key + high + present + first + last } else { usize::MAX as int }
}

pub open spec fn cleanup_width_rule(scope: usize, resource: usize, result: usize) -> bool {
    result == if scope as int + resource + 1 <= usize::MAX { scope as int + resource + 1 } else { usize::MAX as int }
}

pub open spec fn scope_width_rule(scope: usize, result: usize) -> bool {
    result == if scope as int + 16 <= usize::MAX { scope as int + 16 } else { usize::MAX as int }
}

pub open spec fn process_width_rule(scope: usize, agent: usize, cwd: usize, home: usize, result: usize) -> bool {
    result == if scope as int + agent + cwd + home <= usize::MAX { scope as int + agent + cwd + home } else { usize::MAX as int }
}

pub open spec fn cleanup_owner_rule(kind: CleanupKey, result: bool) -> bool {
    result <==> (kind is Home || kind is Process || kind is Worktree)
}

pub open spec fn scan_time_rule(elapsed: u128, result: bool) -> bool {
    result <==> (elapsed < 30 * 1000000000)
}

pub open spec fn selection_size_limit_rule(length: usize, maximum: usize, result: bool) -> bool {
    result <==> (!(maximum < length))
}

pub open spec fn resource_scope_rule(generation: u64, kind: CleanupKey, result: u64) -> bool {
    result == if kind is Skill { 0 } else { generation }
}
}
