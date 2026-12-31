use cma_sandbox_domain::workspace_bootstrap::workspace_bootstrap_rule;
use crate::reconciliation_telemetry_rules::{MAX_DURATION_NANOS, NANOS_PER_SECOND};

verus! {

pub open spec fn workspace_effect_deadline_rule(phase: OpExecPhase, deadline_ms: i64, result: Option<u64>) -> bool {
    match result {
        Some(value) => phase == OpExecPhase::Executing && value as int == deadline_ms as int,
        None => phase != OpExecPhase::Executing || deadline_ms < 0,
    }
}

pub open spec fn workspace_remaining_budget_rule(
    deadline_ms: u64, observed: Result<u128, u128>, result: Option<(u64, u32)>,
) -> bool {
    let time = match observed {
        Ok(since_epoch) => since_epoch as int,
        Err(before_epoch) => -(before_epoch as int),
    };
    let remaining = (deadline_ms as int) * 1_000_000 - time;
    match result {
        Some((seconds, nanos)) => 0 <= remaining <= MAX_DURATION_NANOS
            && nanos < NANOS_PER_SECOND
            && seconds as int * NANOS_PER_SECOND as int + nanos as int == remaining,
        None => remaining < 0 || remaining > MAX_DURATION_NANOS,
    }
}

pub open spec fn workspace_claimed_fence_rule(lease: Option<(&str, u64)>, holder: &str, result: Option<u64>) -> bool {
    match result {
        Some(fence) => lease.is_some() && (lease.unwrap().0@, lease.unwrap().1) == (holder@, fence),
        None => lease.is_none() || lease.unwrap().0@ != holder@,
    }
}

pub open spec fn workspace_parent_rule(
    parent: WorkspaceParent<'_>, child: BootstrapWorkspace<'_>, runtime: BootstrapRuntime<'_>, result: bool,
) -> bool {
    let matching = (parent.bootstrap.sandbox_id@, parent.bootstrap.owner@) == (child.sandbox_id@, child.owner@);
    let unobstructed = parent.bootstrap.credential_delivered && !parent.capturing_checkpoint
        && parent.archive_verified != Some(false);
    result == (matching && unobstructed && (parent.bootstrap.status == SandboxStatus::Active
        || workspace_bootstrap_rule(parent.bootstrap, child, runtime, BootstrapUse::Prepare, true)))
}

pub open spec fn workspace_runtime_rule(generation: Option<u64>, high_water: u64, boot: Option<&str>, result: Option<(u64, &str)>) -> bool {
    let qualified = high_water > 0 && generation == Some(high_water) && boot.is_some() && boot.unwrap()@.len() > 0;
    match result {
        Some((selected, original)) => qualified && selected == high_water && boot == Some(original),
        None => !qualified,
    }
}

pub open spec fn workspace_mutation_plan_rule<Request, Receipt>(
    parent: WorkspaceParent<'_>, child: BootstrapWorkspace<'_>,
    runtime: Option<(Option<u64>, Option<&str>)>, high_water: u64,
    home: Option<WorkspaceHome<Request, Receipt>>, origin: u64,
    result: WorkspaceMutationPlan<'_, Request, Receipt>,
) -> bool {
    let home_observation = match home {
        Some(home) => Some((home.receipt.is_some(), home.released)),
        None => None,
    };
    let allowed = workspace_parent_rule(
        parent, child, BootstrapRuntime { high_water, binding: runtime, home: home_observation }, true,
    );
    let receiver = runtime.is_some() && runtime.unwrap().0 == Some(high_water)
        && high_water > 0 && runtime.unwrap().1.is_some() && runtime.unwrap().1.unwrap()@.len() > 0;
    let storage = home.is_some() && !home.unwrap().released && home.unwrap().receipt.is_some();
    match result {
        WorkspaceMutationPlan::Conflict => !allowed,
        WorkspaceMutationPlan::NotReady => allowed && !(receiver && storage),
        WorkspaceMutationPlan::Authorized { originating_fence, sandbox_id, generation, boot_id, request, receipt } =>
            allowed && receiver && storage
                && (originating_fence, sandbox_id@, generation, boot_id@)
                    == (origin, parent.bootstrap.sandbox_id@, high_water, runtime.unwrap().1.unwrap()@)
                && home.unwrap().request == request && home.unwrap().receipt == Some(receipt),
    }
}
}
