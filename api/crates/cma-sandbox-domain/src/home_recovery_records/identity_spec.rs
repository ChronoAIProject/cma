use crate::runtime_update_records::retained_runtime_version_rule;

verus! {

pub open spec fn home_recovery_source_matches(
    recovery: &SandboxHomeRecovery,
    observed_identity: &str,
    valid: bool,
) -> bool {
    valid <==> (recovery.home_identity@ == observed_identity@ && recovery.source_generation > 0)
}

pub open spec fn home_recovery_position_valid(
    recovery: &SandboxHomeRecovery,
    high_water: u64,
    valid: bool,
) -> bool {
    let has_valid_notice = match recovery.resume_pause {
        Some(pause) => match &pause.notice {
            Some(notice) => retained_runtime_version_rule(notice.as_str(), true),
            None => true,
        },
        None => true,
    };
    valid <==> (recovery.source_generation <= high_water && has_valid_notice)
}

}
