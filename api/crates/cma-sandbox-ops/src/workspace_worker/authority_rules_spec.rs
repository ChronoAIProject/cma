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
    let unobstructed = (parent.credential_delivered, parent.capturing_checkpoint, parent.retirement_pending)
        == (true, false, false);
    result == (matching && unobstructed && (parent.active || parent.profile_bootstrap_ready))
}

pub open spec fn workspace_runtime_rule(generation: Option<u64>, high_water: u64, boot: Option<&str>, result: Option<(u64, &str)>) -> bool {
    let qualified = high_water > 0 && generation == Some(high_water) && boot.is_some() && boot.unwrap()@.len() > 0;
    match result {
        Some((selected, original)) => qualified && selected == high_water && boot == Some(original),
        None => !qualified,
    }
}

pub open spec fn workspace_operation_fields(lease: ParentOperation<'_>) -> (Seq<char>, u64, Seq<char>, i64) {
    (lease.id@, lease.fence, lease.owner@, lease.deadline_ms)
}

pub open spec fn workspace_parent_operation_rule(original: Option<ParentOperation<'_>>, current: Option<ParentOperation<'_>>, same_kind_and_phase: bool, result: bool) -> bool {
    result == ((original.is_none() && current.is_none())
        || (original.is_some() && current.is_some() && same_kind_and_phase
            && workspace_operation_fields(original.unwrap()) == workspace_operation_fields(current.unwrap())))
}

}
