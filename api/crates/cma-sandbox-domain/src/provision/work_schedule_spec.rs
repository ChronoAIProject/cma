verus! {

pub open spec fn sandbox_work_schedule_reset_rule(
    ready_at: Seq<char>,
    attempts: u32,
    lease: &Option<SandboxWorkLease>,
    at: Seq<char>,
) -> bool {
    ready_at == at && attempts == 0 && lease is None
}

pub open spec fn revive_credential_schedule_rule(
    ready_before: Seq<char>,
    attempts_before: u32,
    lease_before: &Option<SandboxWorkLease>,
    updated_before: Seq<char>,
    revision_before: u64,
    ready_after: Seq<char>,
    attempts_after: u32,
    lease_after: &Option<SandboxWorkLease>,
    updated_after: Seq<char>,
    revision_after: u64,
    at: Seq<char>,
    applied: bool,
) -> bool {
    &&& applied == (revision_before < u64::MAX)
    &&& if applied {
        &&& ready_after == at
        &&& attempts_after == 0
        &&& lease_after is None
        &&& updated_after == at
        &&& revision_after as int == revision_before as int + 1
    } else {
        &&& ready_after == ready_before
        &&& attempts_after == attempts_before
        &&& lease_after == lease_before
        &&& updated_after == updated_before
        &&& revision_after == revision_before
    }
}

}
