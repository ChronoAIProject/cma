use cma_types::content_digest::order::{lex_less, ordered_permutation};
use cma_types::resource_access::has_non_whitespace;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn rotation_agent_row(rows: &[RotationAgent<'_>], index: int) -> bool {
    let row = rows@[index];
    &&& has_non_whitespace(row.agent@)
    &&& has_non_whitespace(row.workspace@)
    &&& has_non_whitespace(row.worktree@)
    &&& has_non_whitespace(row.conversation@)
    &&& row.conversation.spec_bytes().len() <= 512
    &&& (index > 0 ==> lex_less(rows@[index - 1].agent.spec_bytes(), row.agent.spec_bytes()))
}

pub open spec fn rotation_agent_prefix(rows: &[RotationAgent<'_>], end: int) -> bool {
    forall |index: int| 0 <= index < end ==> #[trigger] rotation_agent_row(rows, index)
}

pub open spec fn rotation_conversation_keys<'a>(rows: &[RotationAgent<'a>]) -> Seq<(&'a str, ())> {
    Seq::new(rows@.len(), |position: int| (rows@[position].conversation, ()))
}

pub open spec fn distinct_rotation_conversation_prefix(keys: Seq<(&str, ())>, end: int) -> bool {
    forall |index: int| 1 <= index < end ==>
        (#[trigger] keys[index]).0@ != keys[index - 1].0@
}

pub open spec fn rotation_agent_roster_result(rows: &[RotationAgent<'_>], accepted: bool) -> bool {
    if rotation_agent_prefix(rows, rows.len() as int) {
        exists |sorted: Seq<(&str, ())>|
            #[trigger] ordered_permutation(rotation_conversation_keys(rows), sorted)
            && (accepted <==> distinct_rotation_conversation_prefix(sorted, sorted.len() as int))
    } else {
        !accepted
    }
}

}
