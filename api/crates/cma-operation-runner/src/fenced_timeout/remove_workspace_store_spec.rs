verus! {

pub open spec fn removal_budget_sample_result<T, E>(observed: Result<T, E>, result: Option<T>) -> bool {
    match result {
        Some(budget) => observed == Ok(budget),
        None => observed is Err,
    }
}

pub open spec fn removal_binding_read_result<E>(present: bool, observed: Result<bool, E>, result: Option<bool>) -> bool {
    match result {
        Some(affirmative) => present && (affirmative <==> observed == Ok(true)),
        None => !present,
    }
}

pub open spec fn removal_memory_offline_result<E>(observed: RemovalOfflineObservation<E>, result: Result<bool, E>) -> bool {
    match observed {
        RemovalOfflineObservation::Workspace(status) => result matches Ok(removed) && (removed <==> status is Removed),
        RemovalOfflineObservation::ParentNotReady => result matches Ok(removed) && !removed,
        RemovalOfflineObservation::Error(error) => result == Err(error),
    }
}

pub open spec fn removal_offline_effect_result<T>(status: WorkspaceStatus, effect: Option<T>, result: Option<T>) -> bool {
    (status is Removing ==> result == effect) && (!(status is Removing) ==> result is None)
}

pub open spec fn workspace_memory_pin_result(kind: MajorOpKind, target_allowed: bool, action: WorkspaceMemoryPin) -> bool {
    match action {
        WorkspaceMemoryPin::Conflict => !target_allowed,
        WorkspaceMemoryPin::InspectRemovalVictims => target_allowed && kind is RemoveWorkspace,
        WorkspaceMemoryPin::Pin => target_allowed && !(kind is RemoveWorkspace),
    }
}

}
