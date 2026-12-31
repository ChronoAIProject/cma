verus! {
    pub open spec fn settled_rollback_sandbox_eligible(
        status: SandboxStatus, active_work: bool, followup: bool, eligible: bool,
    ) -> bool {
        eligible <==> (status is Active || status is Paused) && !(active_work || followup)
    }

    pub open spec fn rollback_lease_phase_name(phase: OpExecPhase) -> &'static str {
        match phase {
            OpExecPhase::Executing => "executing",
            OpExecPhase::FencingRollback => "fencing_rollback",
        }
    }

    pub open spec fn rollback_boot_matches(stored: Option<Option<&str>>, retained: Option<&str>) -> bool {
        match retained {
            None => stored == Some(None),
            Some(id) => stored.is_some() && stored.unwrap().is_some()
                && stored.unwrap().unwrap()@ == id@,
        }
    }

    pub open spec fn settled_rollback_lease_finality(
        lease: &LeaseObservation<'_>, receipt: RollbackFinality<'_>, terminal_fence: Option<i64>,
        runtime_boot: Option<&str>, generation_high_water: u64, matches: bool,
    ) -> bool {
        matches <==> {
            &&& terminal_fence.is_some() && terminal_fence.unwrap() as int == lease.fence as int
            &&& receipt.committed_phase@ == rollback_lease_phase_name(lease.phase)@
            &&& if lease.kind is UpdateSandboxImage {
                &&& lease.phase is FencingRollback
                &&& receipt.operation@ == lease.id@
                &&& receipt.bounds.write_fence == lease.fence
                &&& receipt.bounds.origin_fence == lease.origin
                &&& receipt.bounds.target_deadline_at_ms == lease.deadline_ms
                &&& rollback_boot_matches(receipt.boot_id, runtime_boot)
                &&& receipt.bounds.generation == generation_high_water
            } else {
                &&& receipt.bounds.write_fence < lease.fence
                &&& receipt.bounds.generation <= generation_high_water
            }
        }
    }
}
