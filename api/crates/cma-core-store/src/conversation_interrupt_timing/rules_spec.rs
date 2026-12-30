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
}
