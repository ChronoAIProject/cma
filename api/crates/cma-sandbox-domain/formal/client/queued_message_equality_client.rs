use cma_sandbox_domain::queued_message::{same_queued_agent_message, QueuedAgentMessage, QueuedMessageState};
use vstd::prelude::*;

verus! {

pub fn check_retained_queued_agent_message_rule(left: &QueuedAgentMessage, right: &QueuedAgentMessage) {
    let equal = same_queued_agent_message(left, right);
    assert(equal ==> left.content@ == right.content@); // checks retained_queued_agent_message_rule with queued_message_equality_client::check_retained_queued_agent_message_rule in queued_message::queue_equality_preserves_payload_and_dispatch_custody
    assert(equal ==> left.sequence == right.sequence && left.state == right.state);
    assert(equal ==> left.dispatch_fenced_at.is_some() == right.dispatch_fenced_at.is_some());
    proof { reveal_strlit("original"); reveal_strlit("replacement"); }
    let original = QueuedAgentMessage {
        sequence: 2, content: "original".to_owned(), payload_sha256: "digest".to_owned(),
        admitted_at: "admitted".to_owned(), state: QueuedMessageState::Queued, dispatch_fenced_at: None,
    };
    let changed = QueuedAgentMessage {
        sequence: 2, content: "replacement".to_owned(), payload_sha256: "digest".to_owned(),
        admitted_at: "admitted".to_owned(), state: QueuedMessageState::Queued, dispatch_fenced_at: None,
    };
    let replay = same_queued_agent_message(&original, &original);
    let refused = same_queued_agent_message(&original, &changed);
    assert(replay && !refused);
}

}
