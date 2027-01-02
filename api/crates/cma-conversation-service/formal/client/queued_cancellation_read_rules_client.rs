use cma_conversation_service::queued_cancellation_read_rules::queued_cancellation_caller;
use cma_types::{SubjectId, resource_access::ResourceActor};
use vstd::prelude::*;

verus! {

pub fn cancellation_read_keeps_human_authority_and_refuses_channel() {
    let human = ResourceActor::Human { subject: SubjectId("a".to_owned()) };
    let channel = ResourceActor::Channel {
        bridge_id: "bridge".to_owned(),
        grant_id: "grant".to_owned(),
        platform: "test".to_owned(),
        chat_id: "chat".to_owned(),
        sender_id: "a".to_owned(),
    };
    proof {
        reveal_strlit("a");
        assert("a"@[0] == 'a');
        assert(!('a').is_whitespace());
        assert(cma_types::resource_access::ordinary_subject_spec(&human) is Some) by {
            assert(0 <= 0 < "a"@.len());
        }
    }
    let current = queued_cancellation_caller(true, &human);
    let revoked = queued_cancellation_caller(false, &human);
    let channel_access = queued_cancellation_caller(true, &channel);
    assert(current && !revoked && !channel_access); // checks queued_cancellation_caller_rule with queued_cancellation_read_rules_client::cancellation_read_keeps_human_authority_and_refuses_channel in queued_cancellation_read_rules::cancellation_read_keeps_human_authority_and_refuses_channel
}

}
