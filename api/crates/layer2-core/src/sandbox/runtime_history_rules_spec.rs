verus! {

pub open spec fn interruption_record_rule(detected: Option<u64>, memory_limit_mib: u32, valid: bool) -> bool {
    valid == (detected is Some && memory_limit_mib > 0)
}

pub open spec fn retained_resource_version_rule(version: &str, valid: bool) -> bool {
    valid == (version@.len() > 0 && version.spec_bytes().len() <= 512
        && !cma_sandbox_domain::home_recovery::has_control_character(version@))
}

pub open spec fn runtime_update_terminal_rule(completed: Option<&str>, failed: Option<&str>, terminal: bool) -> bool {
    terminal == (completed is Some || failed is Some)
}

pub open spec fn legacy_settled_update_rule(facts: LegacySettledUpdate, settled: bool) -> bool {
    settled == (facts.rollback_settled
        && (facts.status is Active || facts.status is Paused)
        && !facts.has_operation && facts.started && facts.has_failure && !facts.has_retained_transition)
}

pub open spec fn failed_revive_candidate_rule(
    kind: MajorOpKind, phase: OpExecPhase, originating_fence: u64, candidate: bool,
) -> bool {
    candidate == (kind is ReviveSandbox && phase is Executing && originating_fence > 0)
}

pub open spec fn failed_revive_deadline_rule(
    detected_seconds: Option<u64>, budget_ms: u128, deadline_ms: i64, matches: bool,
) -> bool {
    matches == (detected_seconds matches Some(seconds)
        && deadline_ms as int == seconds as int * 1_000 + budget_ms as int)
}

}
