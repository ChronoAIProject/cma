use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn legacy_search_rule(prepared: bool, publication: Option<bool>, result: bool) -> bool {
    result <==> (!prepared && publication is Some && !publication->Some_0)
}

pub open spec fn predecessor_origin_rule(record: Result<Option<(bool, bool, bool, bool)>, ()>, receipt: Option<()>, result: Recovery) -> bool {
    match record {
        Err(_) => result is Conflict,
        Ok(None) => (result is Unrecorded <==> receipt is None) && (result is Conflict <==> receipt is Some),
        Ok(Some(fields)) => {
            let modern = fields.0 || fields.1 || fields.2 || fields.3;
            (result is Recorded <==> !modern) && (result is Current <==> modern)
        }
    }
}

pub open spec fn probe_unrecorded_rule(attempts: u32, result: bool) -> bool {
    result <==> (attempts > 0)
}

pub open spec fn reclaim_permitted_rule(retain_previous: bool, entries: Option<usize>, result: bool) -> bool {
    result <==> (!retain_previous && entries is Some)
}

pub open spec fn stage_width_rule(entries: usize, result: bool) -> bool {
    result <==> (1 < entries < 3)
}

pub open spec fn stage_member_rule(name: &str, result: bool) -> bool {
    result <==> (name@ == "new"@ || name@ == "previous"@)
}

pub open spec fn resume_isolation_rule(isolated: bool, staged: Option<()>, result: bool) -> bool {
    result <==> (!(isolated && staged is Some))
}

pub open spec fn new_isolation_rule(record: Option<()>, staged: Option<()>, result: bool) -> bool {
    result <==> (record is None && staged is Some)
}

pub open spec fn isolation_commit_rule(isolated: bool, held: Option<()>, result: bool) -> bool {
    result <==> (!isolated && held is Some)
}

pub open spec fn retired_source_rule(active: bool, held: Option<()>, isolated: bool, reclaim: bool, result: bool) -> bool {
    result <==> (!active && (held is Some || (isolated && reclaim)))
}

pub open spec fn settled_empty_rule(entries: Option<usize>, result: bool) -> bool {
    result <==> (entries is Some && entries->Some_0 == 0)
}

pub open spec fn extraction_queued_rule(moved: bool, queued: Option<bool>, result: bool) -> bool {
    result <==> (moved ==> queued is Some && queued->Some_0)
}

pub open spec fn unlinked_rule(status: i32, result: bool) -> bool {
    result <==> (-1 < status < 1)
}

pub open spec fn allocation_retry_rule(code: Option<i32>, exists: i32, result: bool) -> bool {
    result <==> (code is Some && code->Some_0 == exists)
}
}
