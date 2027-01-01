use vstd::utf8::encode_utf8;
use super::order::snapshot_agent_order_rule;
use super::validation::snapshot_export_agent_rule;

verus! {

pub open spec fn snapshot_distinct_pair(
    earlier: HomeSnapshotConversationIdentity,
    current: HomeSnapshotConversationIdentity,
) -> bool {
    earlier.agent_id@ != current.agent_id@ && earlier.conversation_id@ != current.conversation_id@
}

pub open spec fn snapshot_identity_fresh(
    identities: Seq<HomeSnapshotConversationIdentity>, position: int,
) -> bool {
    forall |earlier: int| 0 <= earlier < position ==>
        snapshot_distinct_pair(#[trigger] identities[earlier], identities[position])
}

pub open spec fn snapshot_identity_fresh_rule(
    identities: Seq<HomeSnapshotConversationIdentity>, position: int, fresh: bool,
) -> bool {
    fresh == snapshot_identity_fresh(identities, position)
}

pub open spec fn snapshot_conversation_id_valid(text: Seq<char>) -> bool {
    &&& 1 <= encode_utf8(text).len() <= 256
    &&& (forall |i: int| 0 <= i < text.len() ==> {
        let code = (#[trigger] text[i]) as u32;
        code > 31 && (code < 127 || code > 159)
    })
    &&& text.len() > 0 ==> !text.first().is_whitespace() && !text.last().is_whitespace()
}

pub open spec fn snapshot_conversation_at(
    identities: Seq<HomeSnapshotConversationIdentity>, position: int,
) -> bool {
    let current = identities[position];
    &&& snapshot_export_agent_rule(encode_utf8(current.agent_id@), true)
    &&& snapshot_conversation_id_valid(current.conversation_id@)
    &&& snapshot_identity_fresh(identities, position)
    &&& (position == 0 || snapshot_agent_order_rule(
        encode_utf8(identities[position - 1].agent_id@), encode_utf8(current.agent_id@), true,
    ))
}

pub open spec fn snapshot_conversation_set_rule(
    identities: Seq<HomeSnapshotConversationIdentity>, accepted: bool,
) -> bool {
    let valid = identities.len() <= 256
        && forall |i: int| 0 <= i < identities.len() ==> #[trigger] snapshot_conversation_at(identities, i);
    &&& valid ==> accepted
    &&& accepted ==> identities.len() <= 256
    &&& accepted ==> forall |i: int| 0 <= i < identities.len() ==> #[trigger] snapshot_conversation_at(identities, i)
}

}
