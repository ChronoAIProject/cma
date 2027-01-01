use cma_runtime_wire::home_snapshot_export::HomeSnapshotConversationIdentity;
use cma_sandbox_adapter::{
    snapshot_conversation_at, snapshot_conversation_set_allowed, snapshot_distinct_pair,
    snapshot_identity_is_fresh,
};
use vstd::prelude::*;
use vstd::string::StringExecFns;

verus! {

pub fn check_snapshot_identity_fresh(
    identities: &[HomeSnapshotConversationIdentity], position: usize,
)
    requires position < identities.len(),
{
    let fresh = snapshot_identity_is_fresh(identities, position);
    let ghost current = identities@[position as int];
    let ghost duplicated = exists |i: int| 0 <= i < position
        && (#[trigger] identities@[i].agent_id@ == current.agent_id@
            || identities@[i].conversation_id@ == current.conversation_id@);
    assert(fresh == !duplicated); // checks snapshot_identity_fresh_rule with snapshot_conversation_set::check_snapshot_identity_fresh in snapshot_export::snapshot_export_conversation_authority_is_bounded_and_ordered
}

pub fn check_snapshot_conversation_set(
    identities: &[HomeSnapshotConversationIdentity], first: usize, second: usize,
)
    requires first < second < identities.len(),
{
    let accepted = snapshot_conversation_set_allowed(identities);
    let ghost distinct = !accepted || (identities.len() <= 256
        && identities@[first as int].agent_id@ != identities@[second as int].agent_id@
        && identities@[first as int].conversation_id@ != identities@[second as int].conversation_id@);
    assert(distinct) by { // checks snapshot_conversation_set_rule with snapshot_conversation_set::check_snapshot_conversation_set in snapshot_export::snapshot_export_conversation_authority_is_bounded_and_ordered
        if accepted {
            assert(snapshot_conversation_at(identities@, second as int));
            assert(snapshot_distinct_pair(identities@[first as int], identities@[second as int]));
        }
    };
}

pub fn check_snapshot_set_examples() {
    let empty = snapshot_conversation_set_allowed(&[]);
    assert(empty);

    let rows = [
        HomeSnapshotConversationIdentity {
            agent_id: String::from_str("a"),
            conversation_id: String::from_str("same"),
        },
        HomeSnapshotConversationIdentity {
            agent_id: String::from_str("b"),
            conversation_id: String::from_str("same"),
        },
    ];
    let fresh_first = snapshot_identity_is_fresh(&rows, 0);
    let fresh_second = snapshot_identity_is_fresh(&rows, 1);
    let accepted = snapshot_conversation_set_allowed(&rows);
    assert(fresh_first && !fresh_second && !accepted) by {
        assert(!snapshot_distinct_pair(rows@[0], rows@[1]));
        assert(!snapshot_conversation_at(rows@, 1));
    };
}

}
