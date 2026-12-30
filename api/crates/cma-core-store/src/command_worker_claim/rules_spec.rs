verus! {
    pub open spec fn worker_candidate_rule(held: bool, stale: bool, row_holds: bool, message: bool, result: Candidate) -> bool {
        let retained = held || (!stale && row_holds);
        match result {
            Candidate::Skip {message_held} => (stale || (message && retained)) && message_held == retained,
            Candidate::Check {message_held} => !stale && !(message && retained) && message_held == retained,
        }
    }

    pub open spec fn worker_parent_fence_rule(matched: bool, result: Parent) -> bool {
        (result == Parent::Current) <==> matched
    }

    pub open spec fn observed_worker_claim_rule(observed: Option<ObservedCommand>, selected: SelectedCommand, result: bool) -> bool {
        !result <==> (observed.is_some() && (observed.unwrap().id@, observed.unwrap().revision) != (selected.id@, selected.revision))
    }

    pub open spec fn interrupt_worker_claim_rule(same: bool, interrupt: bool, expired: bool, result: bool) -> bool {
        !result <==> (!same || !interrupt || expired)
    }

    pub open spec fn interrupt_worker_writes_rule(
        command: Option<u64>, lane: Option<u64>, audit: bool, result: InterruptWrites,
    ) -> bool {
        let exact = (command, lane) == (Some(1u64), Some(1u64));
        match result {
            InterruptWrites::Conflict => !exact,
            InterruptWrites::MissingAudit => exact && !audit,
            InterruptWrites::Applied => exact && audit,
        }
    }
}
