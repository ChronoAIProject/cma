//! Initial and retained Tool Open attachment authority.

use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus};

use crate::{
    agent_tool_open_fence::tool_open_settled_fence,
    agent_tool_open_identity::tool_open_initial,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_tool_attachment_admission_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct InitialOpenAttachment {
    pub incarnation: Option<u64>,
    pub status: AgentStatus,
    pub operation: Option<MajorOpKind>,
}

/// Check the request options only for the original non-restart Tool Open.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires initial_tool_attachment(attachment) ==> match_options.requires(()),
    ensures tool_initial_attachment_rule(attachment, match_options, allowed)
))]
pub fn tool_initial_attachment(
    attachment: InitialOpenAttachment,
    match_options: impl FnOnce() -> bool,
) -> bool {
    tool_open_initial(attachment.incarnation, attachment.status, attachment.operation)
        && match_options()
}

/// Sample the live start fence only for an initial Open and a positive request.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires initial_tool_attachment(attachment) && requested > 0 ==> read_live_fence.requires(()),
    ensures tool_live_attachment_rule(attachment, requested, read_live_fence, allowed)
))]
pub fn tool_live_attachment(
    attachment: InitialOpenAttachment,
    requested: u64,
    read_live_fence: impl FnOnce() -> Option<u64>,
) -> bool {
    tool_open_initial(attachment.incarnation, attachment.status, attachment.operation)
        && requested > 0
        && read_live_fence() == Some(requested)
}

/// Use the completed lease only after the original live authorization refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires
        check_live.requires((requested,)),
        tool_live_attachment_refused(check_live, requested) ==> read_settled.requires(()),
    ensures tool_retained_attachment_rule(requested, check_live, read_settled, allowed)
))]
pub fn tool_retained_attachment(
    requested: u64,
    check_live: impl FnOnce(u64) -> bool,
    read_settled: impl FnOnce() -> (AgentStatus, bool, u64),
) -> bool {
    if check_live(requested) {
        return true;
    }
    let (status, has_lease, observed) = read_settled();
    tool_open_settled_fence(status, has_lease, observed, requested)
}
