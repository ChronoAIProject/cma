verus! {

pub open spec fn starting_parents_rule(parents: &StartingParents<'_>, live: bool) -> bool {
    live <==> {
        &&& parents.sandbox_status is Active && parents.has_runtime
        &&& parents.workspace_status is Ready
        &&& parents.worktree_status is Creating || parents.worktree_status is Ready
        &&& (parents.worktree_agent matches Some(agent) && agent@ == parents.agent@)
        &&& parents.agent_owner@ == parents.sandbox_owner@
        &&& parents.worktree_owner@ == parents.sandbox_owner@
        &&& parents.workspace_sandbox@ == parents.sandbox@
        &&& parents.worktree_sandbox@ == parents.sandbox@
        &&& parents.worktree_workspace@ == parents.workspace@
    }
}

pub open spec fn starting_commit_rule(workspace_owner: &str, sandbox_owner: &str, resolved: bool, owned: bool) -> bool {
    owned <==> workspace_owner@ == sandbox_owner@ && resolved
}

pub open spec fn parent_lease_rule(stored: ParentLease, fence: Result<Option<u64>, ParentLeaseRefusal>) -> bool {
    match stored {
        ParentLease::Absent => fence == Ok::<Option<u64>, ParentLeaseRefusal>(None),
        ParentLease::Unreadable => fence matches Err(refusal) && refusal is Unreadable,
        ParentLease::Fence(written) => match fence {
            Ok(read) => read matches Some(read) && read as int == written as int,
            Err(refusal) => written < 0 && refusal is Negative,
        },
    }
}

pub open spec fn parents_unchanged_rule(
    same_identity: bool, held: Option<&str>, claimed: Option<&str>, unchanged: bool,
) -> bool {
    unchanged <==> same_identity && match (held, claimed) {
        (Some(held), Some(claimed)) => held@ == claimed@,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn startup_receiver_rule(
    asked: &NamedReceiver<'_>, served: Option<(&NamedReceiver<'_>, u32)>, protocol: u32, named: bool,
) -> bool {
    match served {
        None => named <==> asked.epoch is None,
        Some((served, spoken)) => named <==> {
            &&& served.agent@ == asked.agent@ && served.member@ == asked.member@
            &&& served.epoch is Some && served.epoch == asked.epoch
            &&& spoken == protocol
        },
    }
}

}
