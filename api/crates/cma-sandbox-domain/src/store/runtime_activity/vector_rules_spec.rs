use crate::binding::validation::binding_digest_shape;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn activity_counter_index_rule(counter: RuntimeActivityCounter, index: usize) -> bool {
    &&& index < 11
    &&& (index == 0 <==> counter is Desktop)
    &&& (index == 1 <==> counter is CommandAdmission)
    &&& (index == 2 <==> counter is ConversationAdmission)
    &&& (index == 3 <==> counter is ConversationReopen)
    &&& (index == 4 <==> counter is WorkspaceAdmission)
    &&& (index == 5 <==> counter is OwnedWorkspaceAdmission)
    &&& (index == 6 <==> counter is Maintenance)
    &&& (index == 7 <==> counter is WorkNextFence)
    &&& (index == 8 <==> counter is CommandLastOrder)
    &&& (index == 9 <==> counter is CommandNextFence)
    &&& (index == 10 <==> counter is LogProjectionThrough)
}

pub open spec fn activity_row_equality_rule(
    left: &ActivityRowObservation<'_>, right: &ActivityRowObservation<'_>, result: bool,
) -> bool {
    let stamps = (left.id@, left.metadata_sha256@, left.revision, left.last_seq, left.active)
        == (right.id@, right.metadata_sha256@, right.revision, right.last_seq, right.active);
    result == (stamps && left.counters@ =~= right.counters@)
}

#[verifier::prophetic]
pub open spec fn activity_comparisons_defined<'a, T, F: Fn((&'a T, &'a T)) -> bool>(
    left: &'a [T], right: &'a [T], equal: F,
) -> bool {
    forall |i: int|
        #![trigger equal.requires(((&left@[i], &right@[i]),))]
        #![trigger equal.ensures(((&left@[i], &right@[i]),), false)]
        0 <= i < left@.len() && i < right@.len() ==> {
            let pair = ((&left@[i], &right@[i]),);
            &&& equal.requires(pair)
            &&& equal.ensures(pair, false) ==> !equal.ensures(pair, true)
        }
}

#[verifier::prophetic]
pub open spec fn activity_sequence_equality_rule<'a, T, F: Fn((&'a T, &'a T)) -> bool>(
    left: &'a [T], right: &'a [T], equal: F, result: bool,
) -> bool {
    result == (left@.len() == right@.len()
        && forall |i: int| 0 <= i < left@.len()
            ==> #[trigger] equal.ensures(((&left@[i], &right@[i]),), true))
}

pub open spec fn row_scalar_allowed(scalar: char) -> bool {
    32 <= scalar as u32 <= 126 || 160 <= scalar as u32
}

pub open spec fn activity_row_rule(id: &str, revision: Option<u64>, result: bool) -> bool {
    result == (0 < id.spec_bytes().len() <= 512
        && revision != Some(0)
        && forall|i: int| 0 <= i < id@.len() ==> row_scalar_allowed(#[trigger] id@[i]))
}

pub open spec fn activity_row_metadata_rule(id: &str, revision: Option<u64>, digest: &str, result: bool) -> bool {
    result == (activity_row_rule(id, revision, true) && binding_digest_shape(digest, true))
}

pub open spec fn activity_sandbox_row_rule(
    sandbox: &str, recorded: &str, revision: Option<u64>, sequence: Option<u64>, result: bool,
) -> bool {
    result == ((recorded@, true, true) == (sandbox@, revision is Some, sequence is Some))
}

pub open spec fn activity_agent_member_rule(agents: &[&str], id: &str, result: bool) -> bool {
    result == (exists|i: int| 0 <= i < agents@.len() && (#[trigger] agents@[i])@ == id@)
}

pub open spec fn activity_log_rule(
    revision: Option<u64>, sequence: Option<u64>, rows: usize, first: Option<Option<u64>>, result: bool,
) -> bool {
    result == (revision is Some && sequence is Some
        && ((rows, first) == (1usize, Some(sequence))
            || (sequence == Some(0) && (rows, first) == (0usize, None))))
}

}
