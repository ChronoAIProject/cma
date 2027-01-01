//! Process-local desktop session markers and platform inactivity policy wiring.

use std::collections::BTreeSet;
use std::sync::{Mutex, OnceLock};

use cma_sandbox_domain::inactivity;
pub use cma_sandbox_domain::inactivity::{
    inactivity_pause_notice, is_platform_stop_pause_candidate, is_quiet_pause_candidate,
    InactivityPausePreview, InactivityPauseRefusal, SandboxAgentActivity, SandboxAgentLogActivity,
    PLATFORM_SPEND_PAUSE_NOTICE,
};

use super::Sandbox;
use crate::{SandboxId, MAX_PAUSE_AFTER_SECONDS, MIN_PAUSE_AFTER_SECONDS};

static OPEN_DESKTOP_SESSIONS: OnceLock<Mutex<BTreeSet<SandboxId>>> = OnceLock::new();

/// Record a live desktop stream so maintenance cannot classify its Sandbox as
/// idle while the stream is open. The connection's Drop implementation removes
/// the marker; durable command evidence remains the authority for user input.
pub fn register_open_desktop_session(sandbox_id: &SandboxId) {
    OPEN_DESKTOP_SESSIONS
        .get_or_init(|| Mutex::new(BTreeSet::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(sandbox_id.clone());
}

/// Remove the process-local desktop marker after a stream closes.
pub fn unregister_open_desktop_session(sandbox_id: &SandboxId) {
    if let Some(sessions) = OPEN_DESKTOP_SESSIONS.get() {
        sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(sandbox_id);
    }
}

/// Check whether this CMA process currently owns an open desktop stream.
pub fn has_open_desktop_session(sandbox_id: &SandboxId) -> bool {
    OPEN_DESKTOP_SESSIONS.get().is_some_and(|sessions| {
        sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(sandbox_id)
    })
}

pub fn is_inactivity_pause_candidate(
    sandbox: &Sandbox,
    live_agents: &[SandboxAgentActivity],
    now: &str,
    pause_after_seconds: u64,
) -> bool {
    inactivity::is_inactivity_pause_candidate(
        sandbox,
        live_agents,
        now,
        pause_after_seconds,
        (MIN_PAUSE_AFTER_SECONDS, MAX_PAUSE_AFTER_SECONDS),
    )
}

pub(super) fn inactivity_pause_refusal(
    sandbox: &Sandbox,
    live_agents: &[SandboxAgentActivity],
    now: &str,
    pause_after_seconds: u64,
) -> Option<InactivityPauseRefusal> {
    inactivity::inactivity_pause_refusal(
        sandbox,
        live_agents,
        now,
        pause_after_seconds,
        (MIN_PAUSE_AFTER_SECONDS, MAX_PAUSE_AFTER_SECONDS),
    )
}
