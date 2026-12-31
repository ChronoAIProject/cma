use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn log_window_request_rule(window: Window, maximum: u16, permitted: bool) -> bool {
    permitted == match window {
        Window::Page { limit, .. } => 0 < limit <= maximum,
        Window::Range { after, through, limit } => 0 < limit <= maximum && after <= through,
        Window::Prefix { .. } => true,
    }
}

pub open spec fn log_window_bounds_rule(window: Window, head: u64, bounds: Option<(u64, u64)>) -> bool {
    match window {
        Window::Page { after, limit } => {
            let start = vstd::math::min(after as int, head as int);
            bounds matches Some((first, end)) && first == start
                && end == vstd::math::min(start + limit, head as int)
        },
        Window::Range { after, through, limit } => {
            let end = vstd::math::min(through as int, after + limit);
            &&& (bounds is Some) == (after <= through && (end == after || end <= head))
            &&& bounds matches Some(found) ==> found.0 == after && found.1 == end
        },
        Window::Prefix { through } => bounds == if through == 0 || through <= head { Some((0u64, through)) } else { None },
    }
}

pub open spec fn log_window_row_rule(window: Window, sequence: u64, rows: u64, kept: bool) -> bool {
    kept == match window {
        Window::Page { after, limit } => after < sequence && rows < limit,
        Window::Range { after, through, limit } => after < sequence <= through && rows < limit,
        Window::Prefix { through } => sequence <= through && rows < through,
    }
}

pub open spec fn log_window_complete_rule(rows: u64, after: u64, through: u64, complete: bool) -> bool {
    complete == (after + rows == through)
}

pub open spec fn log_window_source_rule<H>(segmented: Option<&H>, prefix_proved: bool, source: WindowSource<'_, H>) -> bool {
    match source {
        WindowSource::Segmented(head) => segmented == Some(head),
        WindowSource::Proved => segmented is None && prefix_proved,
        WindowSource::Unproved => segmented is None && !prefix_proved,
    }
}

pub open spec fn log_window_capacity_rule(after: u64, through: u64, maximum: u64, rows: CompatibilityRows) -> bool {
    match rows {
        CompatibilityRows::Invalid => through < after || (through - after <= maximum && through - after > u16::MAX),
        CompatibilityRows::Exceeded => through - after > maximum,
        CompatibilityRows::Read(count) => after + count == through && count <= maximum,
    }
}

pub open spec fn log_window_next_row_rule(agent: &str, owner: &str, sequence: u64, after: u64, rows: u64, next: bool) -> bool {
    next == (owner@ == agent@ && sequence == after + rows + 1)
}

pub open spec fn log_window_bytes_rule(used: usize, size: usize, budget: usize, charged: Option<usize>) -> bool {
    if budget == usize::MAX {
        charged == Some(used)
    } else {
        &&& (charged is Some) == (used + size <= budget)
        &&& charged matches Some(total) ==> total == used + size
    }
}

pub open spec fn log_answer_range_rule(after: u64, limit: u16, maximum: u16, head: u64, end: Option<u64>) -> bool {
    &&& (end is Some) == (0 < limit <= maximum && after + limit <= head)
    &&& end matches Some(through) ==> through == after + limit
}

pub open spec fn log_bound_command_rule(agent: &str, bound_agent: &str, turn: u64, through: u64, bound: bool) -> bool {
    bound == (agent@ == bound_agent@ && turn <= through)
}

pub open spec fn log_prefix_lineage_rule(stored: &PrefixAgent<'_>, expected: &PrefixAgent<'_>, same: bool) -> bool {
    same == (stored.id@ == expected.id@ && stored.owner@ == expected.owner@ && stored.sandbox@ == expected.sandbox@
        && stored.workspace@ == expected.workspace@ && stored.worktree@ == expected.worktree@
        && stored.creation_worktree@ == expected.creation_worktree@ && stored.created_at@ == expected.created_at@
        && expected.through <= stored.through)
}

}
