//! Compatibility paths for released runtime values.

pub use cma_pools::released_runtime::*;

pub fn version_in(lane: ReleasedLane, release: &layer3_adapter::ReleasedRuntime) -> Option<&str> {
    lane.version_in(release.agent.as_str(), release.machine.as_deref())
}
