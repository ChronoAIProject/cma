use crate::agent_tool_open_fence::tool_open_settled_fence_rule;
use crate::agent_tool_open_identity::tool_open_initial_rule;

verus! {

pub open spec fn initial_tool_attachment(attachment: InitialOpenAttachment) -> bool {
    tool_open_initial_rule(attachment.incarnation, attachment.status, attachment.operation, true)
}

#[verifier::prophetic]
pub open spec fn tool_initial_attachment_rule<R: FnOnce() -> bool>(
    attachment: InitialOpenAttachment, match_options: R, allowed: bool,
) -> bool {
    if initial_tool_attachment(attachment) {
        match_options.ensures((), allowed)
    } else {
        !allowed
    }
}

#[verifier::prophetic]
pub open spec fn tool_live_attachment_rule<R: FnOnce() -> Option<u64>>(
    attachment: InitialOpenAttachment, requested: u64, read_live_fence: R, allowed: bool,
) -> bool {
    if initial_tool_attachment(attachment) && requested > 0 {
        exists |observed: Option<u64>| #[trigger] read_live_fence.ensures((), observed)
            && allowed == (observed == Some(requested))
    } else {
        !allowed
    }
}

#[verifier::prophetic]
pub open spec fn tool_retained_attachment_rule<L: FnOnce(u64) -> bool, S: FnOnce() -> (AgentStatus, bool, u64)>(
    requested: u64, check_live: L, read_settled: S, allowed: bool,
) -> bool {
    (check_live.ensures((requested,), true) && allowed)
        || (check_live.ensures((requested,), false)
            && exists |settled: (AgentStatus, bool, u64)| #[trigger] read_settled.ensures((), settled)
                && tool_open_settled_fence_rule(settled.0, settled.1, settled.2, requested, allowed))
}

#[verifier::prophetic]
pub open spec fn tool_live_attachment_refused<L: FnOnce(u64) -> bool>(
    check_live: L, requested: u64,
) -> bool {
    check_live.ensures((requested,), false)
}

}
