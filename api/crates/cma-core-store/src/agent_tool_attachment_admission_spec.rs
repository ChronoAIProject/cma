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


#[verifier::prophetic]
pub open spec fn tool_initial_options_answer<R: FnOnce() -> bool>(
    attachment: InitialOpenAttachment, read: R,
) -> bool {
    initial_tool_attachment(attachment) ==> attachment_read_answers_once(read)
}

#[verifier::prophetic]
pub open spec fn tool_live_fence_answer<R: FnOnce() -> Option<u64>>(
    attachment: InitialOpenAttachment, requested: u64, read: R,
) -> bool {
    initial_tool_attachment(attachment) && requested > 0 ==> attachment_read_answers_once(read)
}

#[verifier::prophetic]
pub open spec fn tool_retained_fence_answers<L: FnOnce(u64) -> bool, S: FnOnce() -> (AgentStatus, bool, u64)>(
    requested: u64, live: L, settled: S,
) -> bool {
    &&& attachment_input_answers_once(live, requested)
    &&& (tool_live_attachment_refused(live, requested) ==> attachment_read_answers_once(settled))
}

/// A reached observation gives one complete result, including any error.
#[verifier::prophetic]
pub open spec fn attachment_read_answers_once<T, F: FnOnce() -> T>(read: F) -> bool {
    &&& read.requires(())
    &&& exists |answer: T| #[trigger] read.ensures((), answer)
    &&& forall |first: T, second: T|
        #[trigger] read.ensures((), first) && #[trigger] read.ensures((), second)
            ==> first == second
}

/// A reached observation gives one complete result for the actual input.
#[verifier::prophetic]
pub open spec fn attachment_input_answers_once<I, T, F: FnOnce(I) -> T>(read: F, input: I) -> bool {
    &&& read.requires((input,))
    &&& exists |answer: T| #[trigger] read.ensures((input,), answer)
    &&& forall |first: T, second: T|
        #[trigger] read.ensures((input,), first) && #[trigger] read.ensures((input,), second)
            ==> first == second
}
}
