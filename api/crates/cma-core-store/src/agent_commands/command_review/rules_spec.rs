verus! {
    pub open spec fn review_eligible_rule(terminal: bool, dispatched: bool, marked: bool, result: bool) -> bool {
        result == ((terminal, dispatched, marked) == (false, true, true))
    }

    pub open spec fn review_operation_rule(
        parked: StoredValue<i64>, dispatched: Option<u64>, result: Result<bool, ()>,
    ) -> bool {
        let same = parked matches StoredValue::Present(saved)
            && dispatched matches Some(live) && saved as int == live as int;
        (parked is Malformed && result == Err(()))
            || (!(parked is Malformed) && result == Ok(same))
    }

    pub open spec fn review_resume_rule(scanned: usize, limit: usize, last: Option<u64>, result: Option<u64>) -> bool {
        match result {
            Some(order) => limit < scanned && last == Some(order),
            None => limit >= scanned || last.is_none(),
        }
    }

    pub open spec fn review_window_rule(rows: usize, limit: usize, result: usize) -> bool {
        result <= rows && result <= limit && (result == rows || result == limit)
    }

    pub open spec fn review_candidates_rule(candidates: ReviewCandidates) -> bool {
        &&& candidates.owner_kind.0@ == "record.receipt.envelope.owner.kind"@
        &&& candidates.owner_kind.1@ == "person"@
        &&& candidates.status.0@ == "status"@ && candidates.status.1@ == "$in"@
        &&& candidates.status.2@[0]@ == "running"@
        &&& candidates.status.2@[1]@ == "in_progress"@
        &&& candidates.status.2@[2]@ == "waiting_action"@
        &&& candidates.response.0@ == "response_id"@
        &&& candidates.response.1@ == "$type"@ && candidates.response.2@ == "string"@
        &&& candidates.version.0@ == "version"@ && candidates.version.1 == 1
        &&& candidates.parked.0@ == "parked"@ && candidates.parked.1
        &&& candidates.reason.0@ == "reason"@ && candidates.reason.1@ == "invalid_evidence"@
    }
}
