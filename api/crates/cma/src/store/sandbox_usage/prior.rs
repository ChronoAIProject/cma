use layer2_core::{
    sandbox::SandboxStatus,
    sandbox_usage::{SandboxUsage, UsageEvent, UsageEventKind},
};

pub(super) fn prior_lifecycle(
    previous: Option<&SandboxUsage>,
    event: &UsageEvent,
) -> Option<SandboxStatus> {
    let previous = previous?;
    if event.kind == UsageEventKind::Baseline
        || previous.last_observed_at != event.started_at
        || previous.current_allocation() != event.allocation
    {
        return None;
    }
    let status = match previous.status.as_str() {
        "provisioning" => SandboxStatus::Provisioning,
        "active" => SandboxStatus::Active,
        "pausing" => SandboxStatus::Pausing,
        "paused" => SandboxStatus::Paused,
        "reviving" => SandboxStatus::Reviving,
        "rotating" => SandboxStatus::Rotating,
        "retiring" => SandboxStatus::Retiring,
        "failed" => SandboxStatus::Failed,
        "retired" => SandboxStatus::Retired,
        _ => return None,
    };
    Some(status)
}
