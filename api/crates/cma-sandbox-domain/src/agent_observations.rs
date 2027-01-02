//! Recognize the complete default observation state of an Agent.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_observations_spec.rs");

// Rule — An Agent has no observations only when every metadata slot is at its default and both records are absent.
#[cfg_attr(verus_keep_ghost, verus_spec(empty => ensures agent_observations_empty_result(directory, description, source, setup_preview, usage, task, empty)))]
pub fn agent_observations_empty<D, T, S, U, A>(
    directory: Option<&D>,
    description: Option<&T>,
    source: Option<&S>,
    setup_preview: bool,
    usage: Option<&U>,
    task: Option<&A>,
) -> bool {
    directory.is_none()
        && description.is_none()
        && source.is_none()
        && !setup_preview
        && usage.is_none()
        && task.is_none()
}
