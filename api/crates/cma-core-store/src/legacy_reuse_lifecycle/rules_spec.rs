verus! {
    pub open spec fn legacy_reuse_quiescence_rule(current: Phase, next: Phase) -> bool {
        current == Phase::Active && (next == Phase::Pausing || next == Phase::Rotating)
    }

    pub open spec fn legacy_reuse_pending_filter_rule(sandbox_id: &str, result: PendingFilter) -> bool {
        result.sandbox_id@ == sandbox_id@ && result.requires_reuse_marker
            && result.excluded_phase@ == "ready"@
    }

    pub open spec fn legacy_reuse_phase_rule(status: SandboxStatus, phase: Phase) -> bool {
        (phase == Phase::Active && status == SandboxStatus::Active)
        || (phase == Phase::Pausing && status == SandboxStatus::Pausing)
        || (phase == Phase::Rotating && status == SandboxStatus::Rotating)
        || (phase == Phase::Other && status != SandboxStatus::Active
            && status != SandboxStatus::Pausing && status != SandboxStatus::Rotating)
    }
}
