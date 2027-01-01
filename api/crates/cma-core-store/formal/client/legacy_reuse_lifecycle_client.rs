use cma_core_store::legacy_reuse_lifecycle::rules::{
    pending_filter, phase_from_status, requires_pending_check, Phase,
};
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {
    fn pause_or_rotation(current: Phase, next: Phase) {
        let pause = requires_pending_check(Phase::Active, Phase::Pausing);
        assert(pause);
        let rotation = requires_pending_check(Phase::Active, Phase::Rotating);
        assert(rotation); // checks legacy_reuse_quiescence_rule with legacy_reuse_lifecycle_client::pause_or_rotation in legacy_reuse_lifecycle::only_active_pause_or_rotation_checks_for_reuse
        let same = requires_pending_check(Phase::Pausing, Phase::Pausing);
        assert(!same);
        let observed = requires_pending_check(current, next);
        assert(observed <==> current == Phase::Active
            && (next == Phase::Pausing || next == Phase::Rotating));
    }

    fn pending_filter_keeps_original_sandbox(sandbox: &str) {
        proof! { reveal_strlit("ready"); reveal_strlit("pending"); }
        let plan = pending_filter("sandbox-a");
        assert(plan.excluded_phase@ == "ready"@); // checks legacy_reuse_pending_filter_rule with legacy_reuse_lifecycle_client::pending_filter_keeps_original_sandbox in legacy_reuse_lifecycle::reuse_filter_preserves_sandbox_and_unfinished_phase
        assert(plan.excluded_phase@ != "pending"@);
        let observed = pending_filter(sandbox);
        assert(observed.sandbox_id@ == sandbox@ && observed.requires_reuse_marker);
    }

    fn check_status_phase(status: SandboxStatus) {
        let rotating = phase_from_status(SandboxStatus::Rotating);
        assert(rotating == Phase::Rotating); // checks legacy_reuse_phase_rule with legacy_reuse_lifecycle_client::check_status_phase in legacy_reuse_lifecycle::original_sandbox_statuses_keep_their_reuse_phase
        let active = phase_from_status(SandboxStatus::Active);
        assert(active == Phase::Active);
        let paused = phase_from_status(SandboxStatus::Paused);
        assert(paused == Phase::Other);
        let actual = phase_from_status(status);
        assert((actual == Phase::Active) == (status == SandboxStatus::Active));
        assert((actual == Phase::Pausing) == (status == SandboxStatus::Pausing));
        assert((actual == Phase::Rotating) == (status == SandboxStatus::Rotating));
    }
}
