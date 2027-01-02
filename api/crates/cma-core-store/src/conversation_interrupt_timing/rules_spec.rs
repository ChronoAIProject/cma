verus! {
    pub open spec fn interrupt_attempt_rule(previous: Stage, next: Stage, result: bool) -> bool {
        !result <==> (previous != Stage::Backoff || next != Stage::MemberAdmission)
    }

    pub open spec fn interrupt_conflict_code_rule(code: Option<i32>, result: bool) -> bool {
        !result <==> code != Some(112i32)
    }

    pub open spec fn interrupt_record_rule(committed: bool, elapsed_ms: u128, result: Record) -> bool {
        &&& (result == Record::Uncommitted <==> !committed)
        &&& (result == Record::Skip <==> committed && elapsed_ms < 100)
    }

    pub open spec fn interrupt_admission_rule<T>(
        claim: Option<T>, fenced_interrupt: bool, result: (&str, Option<T>),
    ) -> bool {
        let timed = claim.is_some() && fenced_interrupt;
        &&& result.1.is_some() == timed
        &&& (timed ==> result.1 == claim && result.0@ == "agent_interrupt"@)
        &&& (!timed ==> result.0@ == "agent_conversation"@)
    }

    pub open spec fn interrupt_outcome_rule(bound: Result<(), crate::store_error_name::StoreErrorName>, outcome: &str) -> bool {
        outcome@ == match bound {
            Ok(_) => "committed"@,
            Err(crate::store_error_name::StoreErrorName::Conflict) => "conflict"@,
            Err(crate::store_error_name::StoreErrorName::SequenceConflict) => "sequence_conflict"@,
            Err(crate::store_error_name::StoreErrorName::Unavailable) => "unavailable"@,
            Err(_) => "failed"@,
        }
    }

}
