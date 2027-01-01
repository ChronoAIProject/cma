verus! {

pub open spec fn archive_resource_collection_rule(kind: ResourceKind, collection: &str) -> bool {
    collection@ == match kind {
        ResourceKind::Workspace => "workspaces"@,
        ResourceKind::Worktree => "worktrees"@,
        ResourceKind::Agent => "agents"@,
    }
}

pub open spec fn archive_absence_rule(found: bool, allowed: bool) -> bool {
    allowed == !found
}

pub open spec fn archive_resource_rule(
    own: bool, workspace: Option<bool>, worktree: Option<bool>, new: bool, identities: usize, accepted: bool,
) -> bool {
    accepted == (own && workspace != Some(false) && worktree != Some(false) && new && identities <= 100_000)
}

pub open spec fn archive_agent_log_rule(quarantined: bool, complete: bool) -> bool {
    complete == !quarantined
}

}
