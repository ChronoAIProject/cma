verus! {
    pub open spec fn revive_late_grant(
        hard: i64, operation: i64, placement: i64, lease: i64, target: i64,
        refresh: bool, action: ReviveGrantAction,
    ) -> bool {
        let live = hard > lease && operation > 0 && placement > 0;
        let sufficient = operation > lease && placement > lease;
        let renew = refresh && (operation < target || placement < target);
        match action {
            ReviveGrantAction::Refuse => !live || !renew && !sufficient,
            ReviveGrantAction::Refresh { operation: op, placement: place } =>
                live && renew && op == (operation < target) && place == (placement < target),
            ReviveGrantAction::Admit => live && !renew && sufficient,
        }
    }

    pub open spec fn revive_acquisition_rule(
        is_revive: bool, is_executing: bool, claimed: &str, candidate: &str, result: bool,
    ) -> bool {
        result == ((is_revive, is_executing, claimed@) == (true, true, candidate@))
    }

pub open spec fn startup_receiver_operation_rule(
    is_sandbox: bool, phase: OpExecPhase, kind: MajorOpKind, result: bool,
) -> bool {
    result == (is_sandbox && phase is Executing
        && (kind is ProvisionSandbox || kind is ClaimPreparedSandbox || kind is ReviveSandbox))
}

pub open spec fn startup_receiver_opt_in_rule(
    eligible: bool, remaining_ms: u64, result: bool,
) -> bool {
    result == (eligible && 4_000 <= remaining_ms)
}

}
