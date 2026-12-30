verus! {
    pub open spec fn numbered_phase_filter_plan(
        facts: PhaseFilterFacts,
        result: Result<PhaseFilterPlan, PhaseFilterRefusal>,
    ) -> bool {
        let signed_max = i64::MAX as int;
        let fence_fits = facts.fence as int <= signed_max;
        let epoch_fits = facts.owner_epoch as int <= signed_max;
        let generation_fits = facts.runtime_generation as int <= signed_max;
        let pending_epoch = facts.owner_epoch == 0 &&
            (facts.kind is ReviveSandbox || facts.kind is UpdateSandboxImage);
        match result {
            Err(PhaseFilterRefusal::Resource) => !facts.is_sandbox,
            Err(PhaseFilterRefusal::Fence) => facts.is_sandbox && !fence_fits,
            Err(PhaseFilterRefusal::OwnerEpoch) => facts.is_sandbox && fence_fits && !epoch_fits,
            Err(PhaseFilterRefusal::RuntimeGeneration) =>
                facts.is_sandbox && fence_fits && epoch_fits && !generation_fits,
            Ok(plan) => {
                &&& facts.is_sandbox && fence_fits && epoch_fits && generation_fits
                &&& plan.fence as int == facts.fence as int
                &&& plan.runtime_generation as int == facts.runtime_generation as int
                &&& plan.require_lease == facts.require_lease
                &&& match plan.owner_epoch {
                    PhaseOwnerEpoch::Pending => pending_epoch,
                    PhaseOwnerEpoch::Exact(epoch) => !pending_epoch && epoch as int == facts.owner_epoch as int,
                }
                &&& match plan.attempt {
                    PhaseAttempt::LegacyZero => facts.attempt == 0,
                    PhaseAttempt::Exact(attempt) => facts.attempt > 0 && attempt as int == facts.attempt as int,
                }
            }
        }
    }
}
