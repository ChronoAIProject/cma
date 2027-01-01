use cma_sandbox_adapter::{hosted_attachment_order_policy::AttachmentDomain, hosted_link_policy::*};
use vstd::prelude::*;

verus! {

pub fn checks_original_link_coordinates() {
    let stamp = LinkStamp { runtime_epoch: 1, slot_epoch: 2, attachment: Some(3) };
    let exact = link_stamp_matches(stamp, stamp);
    let other_runtime = link_stamp_matches(LinkStamp { runtime_epoch: 2, ..stamp }, stamp);
    let other_slot = link_stamp_matches(LinkStamp { slot_epoch: 3, ..stamp }, stamp);
    let replacement = link_stamp_matches(LinkStamp { attachment: Some(4), ..stamp }, stamp);
    let removed = link_stamp_matches(LinkStamp { attachment: None, ..stamp }, stamp);
    assert(exact && !other_runtime && !other_slot && !replacement && removed); // checks link_stamp_match_rule with hosted_link_checks::checks_original_link_coordinates in hosted_conversation_transport::link_close_uses_exact_original_stamp
}

pub fn checks_only_an_older_agent_link() {
    let agent = Some(AttachmentDomain::Agent);
    let earlier = mutation_link_precedes(agent, 9, 10);
    let same = mutation_link_precedes(agent, 10, 10);
    let later = mutation_link_precedes(agent, 11, 10);
    let sandbox = mutation_link_precedes(Some(AttachmentDomain::Sandbox), 9, 10);
    let absent = mutation_link_precedes(None, 9, 10);
    assert(earlier && !same && !later && !sandbox && !absent); // checks mutation_link_precedes_rule with hosted_link_checks::checks_only_an_older_agent_link in hosted_conversation_transport::link_close_uses_exact_original_stamp
}

}
