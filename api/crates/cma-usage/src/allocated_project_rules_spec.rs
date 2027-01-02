use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn capture_identity_rule(
    stored: &StoredCaptureIdentity<'_>, source: &CaptureIdentity<'_>, result: bool,
) -> bool {
    result == (crate::usage_outbox_rules::text_value(stored.transaction) == Some(source.transaction@)
        && crate::usage_outbox_rules::text_value(stored.sandbox) == Some(source.sandbox@)
        && crate::usage_outbox_rules::text_value(stored.owner) == Some(source.owner@)
        && crate::usage_outbox_rules::text_value(stored.stream) == Some(source.stream@)
        && (stored.revision matches Some(revision) && revision as int == source.revision as int))
}

pub open spec fn capture_is_pending_rule(complete: Option<bool>, result: Option<bool>) -> bool {
    &&& result.is_some() == complete.is_some()
    &&& (result == Some(true)) == (complete == Some(false))
}

pub open spec fn projection_admission_rule(
    stream: &ProjectionCoordinates<'_>, source: &ProjectionSource<'_>, result: ProjectionAdmission,
) -> bool {
    let in_stream = stream.owner@ == source.owner@ && stream.sandbox@ == source.sandbox@
        && stream.first <= source.revision <= stream.last;
    let runtime_pair = source.bindings.runtime_id.is_some() && source.bindings.runtime_generation.is_some();
    let home_pair = source.bindings.home_id.is_some() && source.bindings.home_generation.is_some();
    let covered = source.ended <= source.started
        || ((!source.running || runtime_pair) && (source.disk_gib == 0 || home_pair));
    match result {
        ProjectionAdmission::Corrupt => !in_stream,
        ProjectionAdmission::Hold(reason) => in_stream && (
            reason@ == "source_gap"@ && source.source_gap
            || reason@ == "binding_missing"@ && !source.source_gap && !covered
        ),
        ProjectionAdmission::Wait => in_stream && !source.source_gap && covered
            && stream.projected != source.previous,
        ProjectionAdmission::Project => in_stream && !source.source_gap && covered
            && stream.projected == source.previous,
    }
}

pub open spec fn projection_cursor_rule(stored: Option<i64>, result: Option<u64>) -> bool {
    match result {
        Some(cursor) => stored matches Some(value) && value as int == cursor as int,
        None => stored.is_none() || (stored matches Some(value) && value < 0),
    }
}

pub open spec fn projection_part_rule(start: u64, cursor: u64, page_size: u64, result: Option<u64>) -> bool {
    let offset = cursor as int / 60 - start as int / 60;
    match result {
        Some(part) => page_size > 0 && part as int * page_size <= offset
            && offset < (part as int + 1) * page_size,
        None => offset < 0 || page_size == 0,
    }
}

pub open spec fn projection_writes_rule(
    sequence: u64, cursor: u64, next: u64, complete: bool, revision: u64,
    projected: Option<u64>, result: &ProjectionWrites,
) -> bool {
    &&& result.opening_part.is_some() == (sequence == 0)
    &&& (result.opening_part matches Some(part) ==> part == -1)
    &&& result.steps@ == seq![ProjectionWrite::Evidence, ProjectionWrite::UsageOutbox,
        ProjectionWrite::CaptureCursor, ProjectionWrite::Stream, ProjectionWrite::CompletenessFence]
    &&& result.expected_cursor == cursor
    &&& result.next_cursor == next
    &&& result.complete == complete
    &&& (complete ==> result.projected_revision == Some(revision))
    &&& (!complete ==> result.projected_revision == projected)
}

pub open spec fn projection_matched_rule(matched: u64, result: bool) -> bool {
    result == (0 < matched < 2)
}

pub open spec fn projection_payload_size_rule(size: usize, result: bool) -> bool {
    result == (size <= 524288)
}

pub open spec fn projection_body_retry_rule(transient: bool, duplicate: bool, result: bool) -> bool {
    !result == (!transient && !duplicate)
}

pub open spec fn projection_evidence_count_rule(
    facts: usize, ids: usize, result: Option<usize>,
) -> bool {
    match result {
        None => facts == 0 || ids == 0,
        Some(count) => 0 < count && count <= facts && count <= ids
            && (count == facts || count == ids),
    }
}

pub open spec fn projection_finish_rule<E>(
    commit: ProjectCommit<E>, projected: bool, result: Option<Result<bool, E>>,
) -> bool {
    &&& (result.is_none()) == (commit is Retry)
    &&& (result == Some(Ok(projected))) == (commit is Committed)
    &&& (commit matches ProjectCommit::Failed(error) ==> result == Some(Err(error)))
}

pub open spec fn projection_delay_rule(attempt: usize, result: Option<u64>) -> bool {
    &&& result.is_some() == (1 <= attempt <= 4)
    &&& (result matches Some(millis) ==>
        (attempt == 1 ==> millis == 25)
        && (attempt == 2 ==> millis == 50)
        && (attempt == 3 ==> millis == 100)
        && (attempt == 4 ==> millis == 200))
}

}
