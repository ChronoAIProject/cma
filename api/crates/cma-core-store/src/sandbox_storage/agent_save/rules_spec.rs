verus! {
pub open spec fn agent_save_route_rule(change: AgentChange, route: AgentSaveRoute) -> bool {
    match route {
        AgentSaveRoute::Conflict => !change.same_timeout,
        AgentSaveRoute::Plain => change.same_timeout && !change.adds_debt && !change.owner_scoped,
        AgentSaveRoute::Fenced { parent } => change.same_timeout && (change.adds_debt || change.owner_scoped) && parent == change.adds_debt,
    }
}

pub open spec fn cleanup_parent_rule(accepted: Option<bool>, parent: CleanupParent) -> bool {
    match parent {
        CleanupParent::Admits => accepted is None || accepted == Some(true),
        CleanupParent::Refuses => accepted == Some(false),
    }
}

pub open spec fn agent_save_terms_rule(terms: AgentSaveTerms) -> bool {
    &&& terms.lineage@[0].0@ == "owner"@ && terms.lineage@[0].1@ == "record.owner"@
    &&& terms.lineage@[1].0@ == "sandbox_id"@ && terms.lineage@[1].1@ == "record.sandbox_id"@
    &&& terms.lineage@[2].0@ == "workspace_id"@ && terms.lineage@[2].1@ == "record.workspace_id"@
    &&& terms.lineage@[3].0@ == "worktree_id"@ && terms.lineage@[3].1@ == "record.worktree_id"@
    &&& terms.absent@[0]@ == "channel_reuse_cleanup_execution"@
    &&& terms.absent@[1]@ == "channel_history_seal"@
    &&& terms.kept@[0]@ == "record.title"@
    &&& terms.kept@[1]@ == "record.work.worktree_recoveries"@
    &&& terms.kept@[2]@ == "record.profile"@
    &&& terms.kept@[3]@ == "record.conversation.settings"@
    &&& terms.kept@[4]@ == "record.work.resolved_skills"@
    &&& terms.kept@[5]@ == "record.work.live_skills"@
}

pub open spec fn stored_list_rule<T>(empty: bool, value: T, stored: Option<T>) -> bool {
    if empty { stored is None } else { stored == Some(value) }
}
}
