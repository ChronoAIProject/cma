#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("historical_spec.rs");

/// The recognized steps from the retained Agent event schema.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HistoricalStep {
    WaitForWorkspace,
    AddWorktree,
    MaterializeHome,
    InstallSkill,
    OpenConversation,
    PublishReady,
    PublishConnection,
    DispatchFirstMessage,
    FenceInteraction,
    CloseProcess,
    PublishStopped,
    EnsureProcessClosed,
    RemoveHome,
    RemoveWorktree,
    PublishDeleted,
    RestartConversation,
    RestartTeardown,
    None,
}

/// Recognize the two retained work-step event tags.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_event_tag_rule(tag, result),
))]
pub fn retained_event_tag(tag: Option<&str>) -> bool {
    match tag {
        Some(tag) => tag == "work_step_completed" || tag == "work_step_failed",
        None => false,
    }
}

/// Select the retained actions that count as an initial preparation failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures historical_preparation_step_rule(step, result),
))]
pub fn historical_preparation_step(step: HistoricalStep) -> bool {
    matches!(
        step,
        HistoricalStep::WaitForWorkspace
            | HistoricalStep::AddWorktree
            | HistoricalStep::MaterializeHome
            | HistoricalStep::InstallSkill
            | HistoricalStep::OpenConversation
            | HistoricalStep::PublishReady
    )
}
