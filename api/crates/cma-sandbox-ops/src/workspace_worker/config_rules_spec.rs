verus! {

pub open spec fn workspace_pending_interval_rule(retry: u128, custody: u128, result: WorkspaceInterval) -> bool {
    (result == WorkspaceInterval::Original) == (retry <= custody)
}

pub open spec fn workspace_execution_interval_rule(renewable: bool, current: u128, minimum: u128, result: WorkspaceInterval) -> bool {
    (result == WorkspaceInterval::Alternate) == (!renewable && current < minimum)
}

pub open spec fn workspace_replica_interval_rule(enabled: bool, result: WorkspaceInterval) -> bool {
    (result == WorkspaceInterval::Alternate) == enabled
}

}
