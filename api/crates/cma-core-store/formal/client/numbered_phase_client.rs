use cma_core_store::work_schema::numbered_phase::rules::*;
use cma_sandbox_domain::lease::MajorOpKind;
use vstd::prelude::*;

verus! {
    fn pending_revive_uses_legacy_attempt_and_requires_the_live_lease() {
        let facts = PhaseFilterFacts {
            is_sandbox: true,
            kind: MajorOpKind::ReviveSandbox,
            fence: 7,
            owner_epoch: 0,
            runtime_generation: 14,
            attempt: 0,
            require_lease: true,
        };
        let result = plan(facts);
        assert(result matches Ok(p) && p.owner_epoch is Pending && p.attempt is LegacyZero && p.require_lease && p.fence == 7 && p.runtime_generation == 14); // checks numbered_phase_filter_plan with pending_revive_uses_legacy_attempt_and_requires_the_live_lease in numbered_phase::numbered_phase_predicate_keeps_legacy_custody_and_strict_server_time
    }

    fn other_kinds_keep_exact_epoch_and_attempt() {
        let result = plan(PhaseFilterFacts {
            is_sandbox: true,
            kind: MajorOpKind::PauseSandbox,
            fence: 12,
            owner_epoch: 0,
            runtime_generation: 17,
            attempt: u32::MAX,
            require_lease: false,
        });
        assert(result matches Ok(p)
            && (p.owner_epoch matches PhaseOwnerEpoch::Exact(epoch) && epoch == 0)
            && (p.attempt matches PhaseAttempt::Exact(attempt) && attempt == 4_294_967_295)
            && !p.require_lease);
    }

    fn resource_then_fence_then_epoch_then_generation() {
        let facts = PhaseFilterFacts {
            is_sandbox: false,
            kind: MajorOpKind::UpdateSandboxImage,
            fence: u64::MAX,
            owner_epoch: u64::MAX,
            runtime_generation: u64::MAX,
            attempt: 4,
            require_lease: false,
        };
        let foreign = plan(facts);
        assert(foreign matches Err(PhaseFilterRefusal::Resource));
        let bad_fence = plan(PhaseFilterFacts { is_sandbox: true, ..facts });
        assert(bad_fence matches Err(PhaseFilterRefusal::Fence));
        let bad_epoch = plan(PhaseFilterFacts { is_sandbox: true, fence: 1, ..facts });
        assert(bad_epoch matches Err(PhaseFilterRefusal::OwnerEpoch));
        let bad_generation = plan(PhaseFilterFacts { is_sandbox: true, fence: 1, owner_epoch: 0, ..facts });
        assert(bad_generation matches Err(PhaseFilterRefusal::RuntimeGeneration));
    }
}
