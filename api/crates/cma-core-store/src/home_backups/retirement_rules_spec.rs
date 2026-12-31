verus! {

pub open spec fn home_backup_retirement_seed_rule(
    seed: HomeBackupRetirementSeed, allowed: bool,
) -> bool {
    allowed == (
        seed.state is Active && seed.revision == 1 && seed.next_fence == 1
        && seed.has_lease == false && seed.has_in_flight == false
        && seed.has_last_ready_at == false && seed.has_last_ready_backup_id == false
    )
}

pub open spec fn home_backup_retirement_home_rule(
    observed: HomeBackupRetirementHome<'_>, expected: HomeBackupRetirementHome<'_>, matches: bool,
) -> bool {
    let reference_matches = match (observed.reference, expected.reference) {
        (None, None) => true,
        (Some(left), Some(right)) => left@ == right@,
        _ => false,
    };
    matches == (
        observed.mode@ == expected.mode@
        && observed.source_id@ == expected.source_id@
        && observed.identity@ == expected.identity@
        && reference_matches
    )
}

pub open spec fn home_backup_retirement_action_rule(
    state: HomeBackupScheduleState,
    observed: HomeBackupRetirementHome<'_>,
    expected: HomeBackupRetirementHome<'_>,
    action: HomeBackupRetirementAction,
) -> bool {
    action == if home_backup_retirement_home_rule(observed, expected, true) {
        match state {
            HomeBackupScheduleState::Active => HomeBackupRetirementAction::Advance,
            HomeBackupScheduleState::Retiring => HomeBackupRetirementAction::Replay,
            _ => HomeBackupRetirementAction::Refuse,
        }
    } else {
        HomeBackupRetirementAction::Refuse
    }
}

}
