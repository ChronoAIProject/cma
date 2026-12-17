//! Parent-attempt pacing for `WaitForWorkspace` retries.
use super::super::support::PublicationParents;
use layer2_core::sandbox::SandboxStatus;
use std::time::{Duration, SystemTime};

const PARENT_BACKOFF_BASE_SECS: u64 = 2;
const PARENT_BACKOFF_MAX_SECS: u64 = 15;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ParentWorkPacing {
    attempts: u32,
    ready_at: String,
}

pub(super) fn blocking_parent_work(parents: &PublicationParents) -> ParentWorkPacing {
    let sandbox = &parents.sandbox;
    if sandbox.status == SandboxStatus::Active
        && sandbox.credential.delivered
        && sandbox.lifecycle.operation.is_none()
        && sandbox.lifecycle.checkpoint_capture.is_none()
    {
        ParentWorkPacing {
            attempts: parents.workspace.work.attempts,
            ready_at: parents.workspace.work.ready_at.clone(),
        }
    } else {
        ParentWorkPacing {
            attempts: sandbox.work.attempts,
            ready_at: sandbox.work.ready_at.clone(),
        }
    }
}

pub(super) fn blocking_parent_backoff(
    parents: &PublicationParents,
    at: SystemTime,
) -> Option<Duration> {
    parent_backoff_delay(&blocking_parent_work(parents), at)
}

fn parent_backoff_delay(parent: &ParentWorkPacing, at: SystemTime) -> Option<Duration> {
    let parent_wait = layer2_core::seconds_from_rfc3339(&parent.ready_at)
        .and_then(|seconds| {
            (SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
                .duration_since(at)
                .ok()
        })
        .filter(|wait| !wait.is_zero());
    if parent.attempts == 0 && parent_wait.is_none() {
        return None;
    }
    let shift = parent.attempts.saturating_sub(1).min(3);
    let mut delay =
        Duration::from_secs((PARENT_BACKOFF_BASE_SECS << shift).min(PARENT_BACKOFF_MAX_SECS));
    if let Some(wait) = parent_wait {
        delay = delay.min(wait);
    }
    Some(delay)
}

pub(super) fn defer_due(
    at: SystemTime,
    agent_attempts: u32,
    parent: &ParentWorkPacing,
    publication_aborted: bool,
) -> SystemTime {
    if publication_aborted {
        // Repeated contention survives worker restarts without a hot loop.
        at + Duration::from_secs(1 << agent_attempts.min(4))
    } else if let Some(delay) = parent_backoff_delay(parent, at) {
        at + delay
    } else {
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::rfc3339_at;

    #[test]
    fn defer_due_scales_with_parent_backoff_and_caps_at_parent_ready_at() {
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let past = rfc3339_at(at);
        let active = ParentWorkPacing {
            attempts: 0,
            ready_at: past.clone(),
        };
        assert_eq!(defer_due(at, 0, &active, false), at);
        for (attempts, expected_secs) in [(1, 2), (2, 4), (3, 8), (4, 15), (9, 15)] {
            for ready_at in [rfc3339_at(at + Duration::from_secs(60)), past.clone()] {
                let pacing = ParentWorkPacing { attempts, ready_at };
                assert_eq!(
                    defer_due(at, 0, &pacing, false),
                    at + Duration::from_secs(expected_secs)
                );
            }
        }
        let sooner = ParentWorkPacing {
            attempts: 4,
            ready_at: rfc3339_at(at + Duration::from_secs(5)),
        };
        assert_eq!(
            defer_due(at, 0, &sooner, false),
            at + Duration::from_secs(5)
        );
        let deferred = ParentWorkPacing {
            attempts: 0,
            ready_at: rfc3339_at(at + Duration::from_secs(30)),
        };
        assert_eq!(
            defer_due(at, 0, &deferred, false),
            at + Duration::from_secs(2)
        );
    }
}
