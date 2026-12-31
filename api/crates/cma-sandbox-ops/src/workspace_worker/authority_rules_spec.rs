verus! {

pub open spec fn workspace_effect_deadline_rule(executing: bool, deadline_ms: i64, result: Option<u64>) -> bool {
    match result {
        Some(value) => executing && value as int == deadline_ms as int,
        None => !executing || deadline_ms < 0,
    }
}

pub open spec fn workspace_claimed_fence_rule(lease: Option<(&str, u64)>, holder: &str, result: Option<u64>) -> bool {
    match result {
        Some(fence) => lease.is_some() && (lease.unwrap().0@, lease.unwrap().1) == (holder@, fence),
        None => lease.is_none() || lease.unwrap().0@ != holder@,
    }
}

pub open spec fn workspace_parent_rule(parent: WorkspaceParent<'_>, sandbox: &str, owner: &str, result: bool) -> bool {
    let matching = (parent.sandbox_id@, parent.owner@) == (sandbox@, owner@);
    let unobstructed = parent.credential_delivered && !parent.capturing_checkpoint
        && parent.archive_verified != Some(false);
    result == (matching && unobstructed
        && (parent.status == SandboxStatus::Active || parent.profile_bootstrap_ready))
}

pub open spec fn workspace_runtime_rule(generation: Option<u64>, high_water: u64, boot: Option<&str>, result: Option<(u64, &str)>) -> bool {
    let qualified = high_water > 0 && generation == Some(high_water) && boot.is_some() && boot.unwrap()@.len() > 0;
    match result {
        Some((selected, original)) => qualified && selected == high_water && boot == Some(original),
        None => !qualified,
    }
}

pub open spec fn workspace_mutation_plan_rule<Request, Receipt>(
    parent: WorkspaceParent<'_>, sandbox: &str, owner: &str,
    runtime: Option<(Option<u64>, &str)>, high_water: u64,
    home: Option<WorkspaceHome<Request, Receipt>>, origin: u64,
    result: WorkspaceMutationPlan<'_, Request, Receipt>,
) -> bool {
    let allowed = workspace_parent_rule(parent, sandbox, owner, true);
    let receiver = runtime.is_some() && runtime.unwrap().0 == Some(high_water)
        && high_water > 0 && runtime.unwrap().1@.len() > 0;
    let storage = home.is_some() && !home.unwrap().released && home.unwrap().receipt.is_some();
    match result {
        WorkspaceMutationPlan::Conflict => !allowed,
        WorkspaceMutationPlan::NotReady => allowed && !(receiver && storage),
        WorkspaceMutationPlan::Authorized { originating_fence, sandbox_id, generation, boot_id, request, receipt } =>
            allowed && receiver && storage
                && (originating_fence, sandbox_id@, generation, boot_id@)
                    == (origin, parent.sandbox_id@, high_water, runtime.unwrap().1@)
                && home.unwrap().request == request && home.unwrap().receipt == Some(receipt),
    }
}
}
