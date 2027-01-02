use crate::home_restore_custody::restore_replacement_rule;
use crate::retained_checkpoint_validation::{
    retirement_archive_digests_rule, retirement_archive_header_rule, retirement_archive_phase_rule,
};
use crate::retained_home_validation::{
    restore_disjoint_rule, restore_receipt_header_rule, restore_record_rule, restore_roster_rule,
};

verus! {

pub open spec fn checked_archive_receipt_rule<T, E>(
    header: RetirementArchiveHeader, receipt: Option<T>, invalid: E, result: Result<Option<T>, E>,
) -> bool {
    let valid = retirement_archive_header_rule(header.format, header.operation_is_nil,
        header.operation, header.canonical_operation)
        && retirement_archive_digests_rule(header.digests@[0], header.digests@[1], header.digests@[2]);
    &&& (valid ==> result == Ok(receipt))
    &&& (!valid ==> result == Err(invalid))
}

pub open spec fn checked_archive_status_rule<E>(
    status: SandboxStatus, observed: Option<(Result<(), E>, bool)>, invalid: E, result: Result<(), E>,
) -> bool {
    match observed {
        None => result == Ok(()),
        Some((Err(error), _)) => result == Err(error),
        Some((Ok(_), verified)) => {
            let allowed = retirement_archive_phase_rule(status, verified);
            &&& (allowed ==> result == Ok(()))
            &&& (!allowed ==> result == Err(invalid))
        },
    }
}

pub open spec fn checked_restore_receipt_rule<T, E>(
    record: RestoredHomeRecord, receipt: Option<T>, invalid: E, result: Result<Option<T>, E>,
) -> bool {
    let valid = restore_record_rule(record.restore, record.backup, record.operation, record.requester,
        record.key, record.requested_at, record.observed_at, record.observed, record.attested)
        && restore_replacement_rule(record.evidence, record.attested, record.observed, true);
    &&& (valid ==> result == Ok(receipt))
    &&& (!valid ==> result == Err(invalid))
}

pub open spec fn checked_restore_receipt_header_rule<T, E>(
    header: RestoreReceiptHeader, rosters: T, invalid: E, result: Result<T, E>,
) -> bool {
    let valid = restore_receipt_header_rule(header.inventory, header.home, header.generation,
        header.restored_to, header.completed_at);
    &&& (valid ==> result == Ok(rosters))
    &&& (!valid ==> result == Err(invalid))
}

pub open spec fn restore_receipt_rosters_rule(rosters: RestoreReceiptRosters) -> bool {
    &&& restore_disjoint_rule(rosters.covered_agents@, rosters.uncovered_agents@)
    &&& restore_roster_rule(rosters.covered_agents@)
    &&& restore_roster_rule(rosters.uncovered_agents@)
    &&& restore_roster_rule(rosters.missing_workspaces@)
    &&& restore_roster_rule(rosters.missing_worktrees@)
    &&& restore_roster_rule(rosters.removed_agent_homes@)
    &&& restore_roster_rule(rosters.removed_worktrees@)
}

pub open spec fn checked_retained_pair_rule<V, T, E>(
    checked: Result<V, E>, next: Option<T>, missing: E, result: Result<(V, T), E>,
) -> bool {
    match (checked, next) {
        (Err(error), _) => result == Err(error),
        (Ok(value), Some(next)) => result == Ok((value, next)),
        (Ok(_), None) => result == Err(missing),
    }
}

}
