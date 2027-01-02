use cma_sandbox_contract::native_authority::claim_field_eq;

verus! {

pub open spec fn retained_claim_metadata(
    before: Seq<ClaimField<'_>>,
    name: &str,
    uid: &str,
    version: &str,
    sandbox: Option<&str>,
    after: Seq<ClaimField<'_>>,
) -> bool {
    let assignment = match sandbox {
        None => seq![Absent],
        Some(sandbox) => seq![Present, Text(sandbox)],
    };
    after =~= before + seq![Text(name), Text(uid), Text(version)] + assignment
}

pub open spec fn retained_member_identity(member: NativePoolMember) -> (Seq<char>, Seq<char>, Option<Seq<char>>) {
    (
        member.name@,
        member.uid@,
        match member.pvc_uid {
            Some(uid) => Some(uid@),
            None => None,
        },
    )
}

pub open spec fn same_native_claim_sequences(left: Seq<ClaimField<'_>>, right: Seq<ClaimField<'_>>) -> bool {
    left.len() == right.len()
        && forall|i: int| 0 <= i < left.len() ==> claim_field_eq(#[trigger] left[i], right[i])
}

pub open spec fn recorded_field_sequences_equal(
    left: Option<Seq<ClaimField<'_>>>, right: Option<Seq<ClaimField<'_>>>,
) -> bool {
    &&& (left is Some) == (right is Some)
    &&& (left is Some && right is Some ==> same_native_claim_sequences(left->0, right->0))
}

pub open spec fn retained_cleanup_members_equal(
    left: Seq<NativePoolMember>, right: Seq<NativePoolMember>,
) -> bool {
    left.len() == right.len()
        && forall|i: int| 0 <= i < left.len() ==>
            retained_member_identity(#[trigger] left[i]) == retained_member_identity(right[i])
}

pub open spec fn recorded_vector_fields<'a>(fields: &Option<Vec<ClaimField<'a>>>) -> Option<Seq<ClaimField<'a>>> {
    match fields {
        Some(fields) => Some(fields@),
        None => None,
    }
}

pub open spec fn recorded_slice_fields<'a>(fields: Option<&[ClaimField<'a>]>) -> Option<Seq<ClaimField<'a>>> {
    match fields {
        Some(fields) => Some(fields@),
        None => None,
    }
}

pub open spec fn retained_cleanup_view(observation: &RetainedCleanupObservation<'_>, view: RetainedCleanup<'_>) -> bool {
    &&& view.request@ == observation.request@
    &&& recorded_slice_fields(view.recorded) == recorded_vector_fields(&observation.recorded)
    &&& view.members == observation.members
}

pub open spec fn retained_cleanup_equal(left: RetainedCleanup<'_>, right: RetainedCleanup<'_>) -> bool {
    &&& same_native_claim_sequences(left.request@, right.request@)
    &&& recorded_field_sequences_equal(recorded_slice_fields(left.recorded), recorded_slice_fields(right.recorded))
    &&& retained_cleanup_members_equal(left.members@, right.members@)
}

pub open spec fn retained_cleanup_observation_equal(
    left: &RetainedCleanupObservation<'_>, right: &RetainedCleanupObservation<'_>,
) -> bool {
    &&& same_native_claim_sequences(left.request@, right.request@)
    &&& recorded_field_sequences_equal(recorded_vector_fields(&left.recorded), recorded_vector_fields(&right.recorded))
    &&& retained_cleanup_members_equal(left.members@, right.members@)
}

pub open spec fn retained_cleanup_identity(left: RetainedCleanup<'_>, right: RetainedCleanup<'_>, result: bool) -> bool {
    result == retained_cleanup_equal(left, right)
}

}
