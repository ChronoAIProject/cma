verus! {

pub open spec fn publication_operation_rule(lease: LeaseObservation<'_>, holder: &str, fence: u64, result: Option<MajorOpKind>) -> bool {
    result == {
        let held = lease.id@ != ""@ && holder@ != ""@ && lease.owner@ == holder@ && lease.fence == fence && 0 < lease.origin <= fence;
        let agent = lease.kind is StartAgent || lease.kind is Turn || lease.kind is StopAgent || lease.kind is RestartAgent || lease.kind is DeleteAgent;
        if held && agent { Some(lease.kind) } else { None }
    }
}

pub open spec fn publication_marker_rule(cleanup: bool, marked: bool, entries: usize, result: MarkerNeed) -> bool {
    result == MarkerNeed { last: cleanup || marked, repeat: (cleanup || marked) && entries == 0 }
}

pub open spec fn publication_reader_rule(reconciles: bool, need: MarkerNeed, marked: bool, full: bool, operation: Option<MajorOpKind>, result: HistoryReader) -> bool {
    match result {
        HistoryReader::Conversation => reconciles,
        HistoryReader::Settlement(kind) => !reconciles && operation == Some(kind) && ((need.last && !marked) || full),
        HistoryReader::Publication(kind) => !reconciles && operation == Some(kind) && (!need.last || marked) && !full,
        HistoryReader::Other => !reconciles && operation is None,
    }
}

pub open spec fn publication_stop_rule(lease: Option<LeaseObservation<'_>>, holder: &str, fence: u64, result: bool) -> bool {
    result == (lease matches Some(lease) && lease.kind is StopAgent && lease.phase is Executing && lease.fence == fence && lease.owner@ == holder@)
}

pub open spec fn publication_close_failure_rule(failure: CloseFailure<'_>, result: bool) -> bool {
    result == {
        &&& failure.ordinary && !failure.single_marker
        &&& failure.current is Stopping && failure.next is Stopping
        &&& failure.holds_stop && failure.same_lease
        &&& failure.entries < failure.limit && failure.space is Normal
        &&& !failure.changes_worktree && !failure.writes_event
        &&& failure.logged matches Some(logged)
            && (logged.kind matches Some(kind) && kind@ == "work_step_failed"@)
            && (logged.step matches Some(step) && step@ == "close_process"@)
    }
}

pub open spec fn publication_close_retry_rule(ordinary: bool, reader: HistoryReader, status: AgentStatus, holds: bool, first: bool, same_marker: bool, result: bool) -> bool {
    result == (ordinary && reader == HistoryReader::Publication(MajorOpKind::StopAgent) && status is Stopping && holds && (first || same_marker))
}

pub open spec fn publication_bounded_rule(ordinary: bool, retry: bool, enabled: bool, bounded_log: bool, result: BoundedRead) -> bool {
    &&& result.selected == (ordinary && bounded_log && (retry || enabled))
    &&& result.bounded == (ordinary && bounded_log && enabled)
}

pub open spec fn publication_reuse_rule(same_agent: bool, same_proof: bool, same_reader: bool, result: bool) -> bool {
    result == (same_agent && same_proof && same_reader)
}

#[verifier::prophetic]
pub open spec fn publication_read_rule<F: FnOnce() -> bool>(ordinary: bool, first: bool, repeat: bool, recent: F, enabled: bool, read: BoundedRead, result: HistoryRead) -> bool {
    let kept = read.bounded && (first || (repeat && recent.ensures((), true)));
    let known = ordinary && (first || repeat);
    match result {
        HistoryRead::Kept => kept,
        HistoryRead::Complete(ReadDecision::FullRequired) => !kept && !known,
        HistoryRead::Complete(ReadDecision::FlagDisabled) => !kept && known && !enabled,
        HistoryRead::Complete(ReadDecision::CohortExcluded) => !kept && known && enabled && !read.selected,
        HistoryRead::Complete(ReadDecision::AuditDue) => !kept && known && enabled && read.selected,
        HistoryRead::Complete(_) => false,
    }
}

pub open spec fn publication_proof_rule(retry: bool, marked: bool, same_marker: bool, result: ReadDecision) -> bool {
    result == if retry && marked && !same_marker { ReadDecision::MarkerConflict } else { ReadDecision::Proof }
}

pub open spec fn publication_label_rule(reader: HistoryReader, result: &str) -> bool {
    result@ == match reader {
        HistoryReader::Settlement(_) => "capacity_settlement"@,
        HistoryReader::Conversation => "conversation_publication"@,
        _ => "worker_publication"@,
    }
}

pub open spec fn publication_step_rule(reader: HistoryReader, step: &str, result: WorkerStep<'_>) -> bool {
    match result {
        WorkerStep::CapacitySettlement(name) => reader is Settlement && name@ == step@,
        WorkerStep::Other(name) => !(reader is Settlement) && name@ == step@,
    }
}

pub open spec fn publication_last_rule(need: MarkerNeed, sequence: u64, head: u64, result: bool) -> bool {
    result == (need.last && sequence == head)
}

pub open spec fn publication_audit_rule(audited: bool, counted: bool, result: bool) -> bool {
    result == (audited && !counted)
}

} // verus!
