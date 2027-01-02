use crate::agent_sandbox::model::dns_label_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn pod_uid_rule(bytes: Seq<u8>) -> bool {
    dns_label_rule(bytes)
}


pub open spec fn reopen_outcome_matches(slot: (&str, &str), outcome: ReopenOutcome<'_>) -> bool {
    match outcome {
        ReopenOutcome::Reopened(agent, conversation) => (agent@, conversation@) == (slot.0@, slot.1@),
        ReopenOutcome::AgentFault(agent) => agent@ == slot.0@,
    }
}

pub open spec fn reopen_batch_receipt_result(
    request: (u64, &str), reply: (u64, &str),
    slots: &[(&str, &str)], outcomes: &[ReopenOutcome<'_>], accepted: bool,
) -> bool {
    let header = (request.0, request.1@) == (reply.0, reply.1@) && slots.len() == outcomes.len();
    let ordered = forall |i: int| 0 <= i < slots.len()
        ==> reopen_outcome_matches(#[trigger] slots@[i], outcomes@[i]);
    let unique = forall |i: int, j: int| #![trigger slots@[i], slots@[j]]
        0 <= i < j < slots.len() ==> slots@[i].0@ != slots@[j].0@;
    accepted <==> header && ordered && unique
}

}
