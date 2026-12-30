verus! {

pub open spec fn provision_sandbox_executes_result(
    kind: MajorOpKind, phase: OpExecPhase, result: bool,
) -> bool {
    result <==> (kind is ProvisionSandbox && phase is Executing)
}

pub open spec fn provision_uses_issuer_result(
    source: ProvisionCredentialSource, result: bool,
) -> bool {
    !result <==> (source is Provided || source is Binding)
}

pub open spec fn provision_clone_depth_result(admitted: Option<u32>, configured: u32, result: u32) -> bool {
    admitted == Some(result) || (admitted is None && result == configured)
}

pub open spec fn provision_rollback_entry_result(kind: MajorOpKind, enter: bool) -> bool {
    enter == (kind is ProvisionSandbox)
}

pub open spec fn provision_rollback_dispatch_result<Detached, Guard>(
    observed: ProvisionRollbackObservation<Detached, Guard>,
    action: ProvisionRollbackAction<Detached, Guard>,
) -> bool {
    match action {
        ProvisionRollbackAction::CheckPlacement =>
            (observed matches ProvisionRollbackObservation::Journal(true))
            || (observed matches ProvisionRollbackObservation::InitialDetached(true))
            || (observed matches ProvisionRollbackObservation::InitialGuard(true)),
        ProvisionRollbackAction::ReadInitialDetached =>
            observed matches ProvisionRollbackObservation::Journal(false),
        ProvisionRollbackAction::ReadInitialGuard =>
            observed matches ProvisionRollbackObservation::InitialDetached(false),
        ProvisionRollbackAction::ConfirmLocal =>
            observed matches ProvisionRollbackObservation::InitialGuard(false),
        ProvisionRollbackAction::ConfirmUnsent =>
            observed matches ProvisionRollbackObservation::Placement(true),
        ProvisionRollbackAction::Finish(confirmed) => (
            (confirmed && (observed matches ProvisionRollbackObservation::Unsent(true)))
            || (!confirmed && ((observed matches ProvisionRollbackObservation::Placement(false))
                || (observed matches ProvisionRollbackObservation::Fenced(false))))
        ),
        ProvisionRollbackAction::ReadDetached =>
            observed matches ProvisionRollbackObservation::Unsent(false),
        ProvisionRollbackAction::FenceDetached(detached) =>
            observed matches ProvisionRollbackObservation::Detached(Some(actual)) && actual == detached,
        ProvisionRollbackAction::ReadGuard =>
            observed matches ProvisionRollbackObservation::Detached(None),
        ProvisionRollbackAction::FenceGuard(guard) =>
            observed matches ProvisionRollbackObservation::Guard(Some(actual)) && actual == guard,
        ProvisionRollbackAction::FenceProvider =>
            observed matches ProvisionRollbackObservation::Guard(None),
        ProvisionRollbackAction::RecheckPlacement =>
            observed matches ProvisionRollbackObservation::Fenced(true),
    }
}

pub open spec fn provision_home_inventory_match(
    target: (&str, &str), rows: Seq<(&str, &str)>, index: int,
) -> bool {
    0 <= index < rows.len()
        && (rows[index].0@, rows[index].1@) == (target.0@, target.1@)
}

pub open spec fn provision_home_inventory_result(
    target: (&str, &str), rows: &[(&str, &str)], selected: ProvisionHomeSelection,
) -> bool {
    match selected {
        ProvisionHomeSelection::Missing => forall|index: int|
            !#[trigger] provision_home_inventory_match(target, rows@, index),
        ProvisionHomeSelection::Unique(index) => provision_home_inventory_match(target, rows@, index as int)
            && forall|other: int| #[trigger] provision_home_inventory_match(target, rows@, other)
                ==> other == index as int,
        ProvisionHomeSelection::Duplicate => exists|first: int, second: int| first < second
            && provision_home_inventory_match(target, rows@, first)
            && provision_home_inventory_match(target, rows@, second),
    }
}

}
