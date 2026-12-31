//! Classify the persisted manual image-update intention.
use layer2_core::sandbox::{Sandbox, SandboxStatus};

pub enum ManualUpdateDecision {
    Schedule { target: String, followup: bool },
    AlreadyActiveOrOpen,
    None,
}

// formal: core — Project legacy Sandbox status, retained target and queued request, return exact proved selected target and followup flag | operation_rules::manual_update
pub fn classify_manual_update(sandbox: &Sandbox) -> ManualUpdateDecision {
    use crate::operation_rules::{manual_update, ManualUpdate, QueuedUpdate};
    let followup = sandbox.pending_followup_update();
    let queued = sandbox
        .open_runtime_update_request()
        .filter(|request| !request.automatic)
        .map(|request| QueuedUpdate {
            target: &request.target_version,
            started: request.started_at.is_some(),
            failed: request.failure.is_some(),
        });
    match manual_update(
        followup,
        queued,
        sandbox.status == SandboxStatus::Active,
        sandbox.status == SandboxStatus::Paused,
        sandbox.in_flight_operation().is_some(),
        sandbox.retained_runtime_binding().is_some(),
    ) {
        ManualUpdate::Schedule { target, followup } => ManualUpdateDecision::Schedule {
            target: target.into(),
            followup,
        },
        ManualUpdate::AlreadyActiveOrOpen => ManualUpdateDecision::AlreadyActiveOrOpen,
        ManualUpdate::None => ManualUpdateDecision::None,
    }
}
