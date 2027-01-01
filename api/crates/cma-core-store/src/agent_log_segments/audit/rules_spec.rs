verus! {

pub open spec fn agent_log_audit_commit_rule<E>(outcome: &CommitResolution<E>, confirmed: bool) -> bool {
    confirmed == (*outcome is Committed)
}

pub open spec fn agent_log_audit_unit_start_rule(running: bool, promoting: bool, start: UnitStart) -> bool {
    &&& (start is Settled) == !running
    &&& (start is Promote) == (running && promoting)
}

pub open spec fn agent_log_audit_unit_report_rule(result: UnitResult, report: UnitReport) -> bool {
    &&& (report is Progress) == (result is Promoted)
    &&& (report is Quarantine) == (result is Corrupt || result is SequenceConflict)
}

pub open spec fn audit_position_kept<H>(current: LogPosition<'_, H>, captured: LogPosition<'_, H>) -> bool {
    &&& current.incarnation@ == captured.incarnation@
    &&& current.revision >= captured.revision
    &&& current.last >= captured.last
    &&& current.ordinal >= captured.ordinal
}

#[verifier::prophetic]
pub open spec fn agent_log_audit_snapshot_answers_once<'a, H, F: Fn(&'a H, &'a H) -> bool>(
    current: LogPosition<'a, H>, captured: LogPosition<'a, H>, equal: F,
) -> bool {
    audit_position_kept(current, captured) && current.revision == captured.revision
        ==> crate::rules::answers_one_result_for(equal, current.head, captured.head)
}

#[verifier::prophetic]
pub open spec fn agent_log_audit_snapshot_rule<'a, H, F: Fn(&'a H, &'a H) -> bool>(
    current: LogPosition<'a, H>, captured: LogPosition<'a, H>, equal: F, follows: bool,
) -> bool {
    let compared = current.revision == captured.revision;
    if follows {
        audit_position_kept(current, captured)
            && (compared ==> equal.ensures((current.head, captured.head), true))
    } else {
        !audit_position_kept(current, captured)
            || (compared && equal.ensures((current.head, captured.head), false))
    }
}

pub open spec fn audit_seal_continues<D>(
    prefix: CheckedPrefix, head: UnitHead<'_, D>, seal: UnitSeal<'_, D>,
) -> bool {
    &&& prefix.next_ordinal < head.ordinal
    &&& seal.agent@ == head.agent@
    &&& seal.incarnation@ == head.incarnation@
    &&& seal.ordinal == prefix.next_ordinal
    &&& prefix.bytes + seal.bytes == seal.prefix_bytes
}

pub open spec fn audit_unit_extends(prefix: CheckedPrefix, first: i64, last: i64, maximum: i64) -> bool {
    &&& first == prefix.entries + 1
    &&& 0 <= last - prefix.entries <= maximum
    &&& last - prefix.entries <= i64::MAX
}

#[verifier::prophetic]
pub open spec fn agent_log_audit_bounds_answers_once<'a, D, F: Fn(&'a D, &'a D) -> bool>(
    prefix: CheckedPrefix, checked: &'a D, head: UnitHead<'a, D>, seal: Option<UnitSeal<'a, D>>, equal: F,
) -> bool {
    prefix.entries < i64::MAX ==> match seal {
        Some(sealed) => audit_seal_continues(prefix, head, sealed)
            ==> crate::rules::answers_one_result_for(equal, sealed.previous, checked),
        None => prefix.next_ordinal == head.ordinal ==> crate::rules::answers_one_result_for(equal, head.previous, checked),
    }
}

#[verifier::prophetic]
pub open spec fn agent_log_audit_bounds_rule<'a, D, F: Fn(&'a D, &'a D) -> bool>(
    prefix: CheckedPrefix, checked: &'a D, head: UnitHead<'a, D>, seal: Option<UnitSeal<'a, D>>,
    maximum: i64, equal: F, bounds: Option<UnitBounds>,
) -> bool {
    let (unit, previous, continues) = match seal {
        Some(seal) => (UnitBounds { first: seal.first, last: seal.last, bytes: seal.bytes, tail: false },
            seal.previous, audit_seal_continues(prefix, head, seal)),
        None => (UnitBounds { first: head.first, last: head.last, bytes: head.bytes, tail: true },
            head.previous, prefix.next_ordinal == head.ordinal),
    };
    let admitted = continues && audit_unit_extends(prefix, unit.first, unit.last, maximum);
    match bounds {
        Some(found) => found == unit && admitted && equal.ensures((previous, checked), true),
        None => !admitted || equal.ensures((previous, checked), false),
    }
}

pub open spec fn agent_log_audit_seal_step_rule<D>(extra: Option<&D>, next: i64, active: i64, step: SealStep) -> bool {
    match step {
        SealStep::Refuse => extra is Some,
        SealStep::Tail => extra is None && next == active,
        SealStep::Read => extra is None && next != active,
    }
}

pub open spec fn agent_log_audit_row_rule(
    agent: &str, row: UnitRow<'_>, next: i64, last: i64, admitted: bool,
) -> bool {
    admitted == {
        &&& row.agent@ == agent@
        &&& row.sequence == next
        &&& next <= last
        &&& row.creation == (next == 1)
    }
}

pub open spec fn agent_log_audit_consumption_rule(
    owner: u64, fact: Option<QueuedFact>, entry: u64, admitted: bool,
) -> bool {
    admitted == (owner < entry && fact == Some(QueuedFact { sequence: owner, consumed_by: None }))
}

pub open spec fn agent_log_audit_queued_fact_rule(
    sequence: u64, waiting: bool, fact: Option<QueuedFact>, current: bool,
) -> bool {
    current == (fact matches Some(fact) && fact.sequence == sequence
        && (waiting ==> fact.consumed_by is None))
}

pub open spec fn agent_log_audit_queued_source_rule(
    agent: &str, sequence: u64, payload: &str, row: QueuedSource<'_>, matches: bool,
) -> bool {
    matches == {
        &&& row.agent@ == agent@
        &&& row.sequence == sequence
        &&& row.payload matches Some(observed) && observed@ == payload@
    }
}

pub open spec fn agent_log_audit_renewal_rule(first: i64, next: i64, now: i64, expires: i64, due: bool) -> bool {
    first <= next && next - first < i64::MAX && expires >= 0 ==>
        due == ((next - first + 1) % 128 == 0 || now >= expires - 15_000)
}

pub open spec fn agent_log_audit_complete_rule(next: i64, bytes: i64, unit: UnitBounds, complete: bool) -> bool {
    complete == (next == unit.last + 1 && bytes == unit.bytes)
}

pub open spec fn agent_log_audit_checkpoint_rule(
    prefix: CheckedPrefix, unit: UnitBounds, bytes: i64, through: i64, lifetime: i64,
    checkpoint: Option<CheckedPrefix>,
) -> bool {
    let total = prefix.bytes + bytes;
    &&& (checkpoint is Some) == {
        &&& i64::MIN <= total <= i64::MAX
        &&& prefix.next_ordinal < i64::MAX
        &&& unit.tail ==> unit.last == through && total == lifetime
    }
    &&& checkpoint matches Some(after) ==> after.next_ordinal == prefix.next_ordinal + 1
        && after.entries == unit.last && after.bytes == total
}

pub open spec fn agent_log_audit_index_rule(
    turn: u64, entries: i64, index: Option<IndexPosition>, resumes: bool,
) -> bool {
    resumes == (index matches Some(index) && index.turn == turn && index.through == entries)
}

pub open spec fn agent_log_audit_tool_rule<T>(
    called: bool, record: ToolRecord<'_, T>, choice: ToolChoice<'_, T>,
) -> bool {
    match record {
        ToolRecord::Foreign => choice is Refused,
        ToolRecord::Absent => if called { choice is Absent } else { choice is Uncalled },
        ToolRecord::Tool(tool) => if called { choice == ToolChoice::Stored(tool) } else { choice is Uncalled },
    }
}

pub open spec fn agent_log_audit_batch_rule(
    rows: usize, used: usize, previous: Option<usize>, size: usize, push: BatchPush,
) -> bool {
    let old = match previous { Some(old) => old as int, None => 0 };
    let total = used - old + size;
    let refused = size > 262_144 || old > used || total > usize::MAX;
    &&& (push is Refused) == refused
    &&& (push is Full) == (!refused && (total > 1_048_576 || (previous is None && rows == 128)))
    &&& push matches BatchPush::Admitted(bytes) ==> bytes == total
}

pub open spec fn agent_log_audit_promotion_step_rule(exhausted: bool, tail: bool, step: PromotionStep) -> bool {
    &&& (step is Continue) == !exhausted
    &&& (step is Complete) == (exhausted && tail)
}

pub open spec fn agent_log_audit_install_start_rule(
    status: AuditStatus, expires: i64, staged: bool, start: InstallStart,
) -> bool {
    &&& (start is Installed) == (status is Installed)
    &&& (start is Ready) == (status is Complete && expires == 0 && !staged)
}

#[verifier::prophetic]
pub open spec fn agent_log_audit_install_current_answers_once<
    'a, A, H, F: Fn(&'a A, &'a A) -> bool, G: Fn(&'a H, &'a H) -> bool,
>(
    agents: (&'a A, &'a A), heads: (&'a H, &'a H), same_agent: F, same_head: G,
) -> bool {
    &&& crate::rules::answers_one_result_for(same_agent, agents.0, agents.1)
    &&& (same_agent.ensures(agents, true) ==> crate::rules::answers_one_result_for(same_head, heads.0, heads.1))
}

#[verifier::prophetic]
pub open spec fn agent_log_audit_install_current_rule<
    'a, A, H, F: Fn(&'a A, &'a A) -> bool, G: Fn(&'a H, &'a H) -> bool,
>(agents: (&'a A, &'a A), heads: (&'a H, &'a H), same_agent: F, same_head: G, current: bool) -> bool {
    if current {
        same_agent.ensures(agents, true) && same_head.ensures(heads, true)
    } else {
        same_agent.ensures(agents, false) || same_head.ensures(heads, false)
    }
}

pub open spec fn agent_log_audit_install_coverage_rule(
    prefix: CheckedPrefix, last: i64, lifetime: i64, ordinal: i64, covered: bool,
) -> bool {
    covered == {
        &&& prefix.entries == last
        &&& prefix.bytes == lifetime
        &&& prefix.next_ordinal == ordinal + 1
    }
}

pub open spec fn agent_log_audit_record_size_rule(record: StoredRecord, size: usize, fits: bool) -> bool {
    fits == (size <= match record {
        StoredRecord::Progress => 1_048_576int,
        StoredRecord::Projection => 262_144int,
    })
}

}
