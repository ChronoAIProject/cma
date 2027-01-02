use cma_sandbox_contract::native_authority::same_native_claim_fields;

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

pub open spec fn retained_cleanup_equal(left: RetainedCleanup<'_>, right: RetainedCleanup<'_>) -> bool {
    &&& same_native_claim_fields(left.request, right.request)
    &&& (left.recorded is Some) == (right.recorded is Some)
    &&& ((left.recorded matches Some(a) && right.recorded matches Some(b))
        ==> same_native_claim_fields(a, b))
    &&& left.members@.len() == right.members@.len()
    &&& forall|i: int| 0 <= i < left.members@.len() ==>
        retained_member_identity(#[trigger] left.members@[i]) == retained_member_identity(right.members@[i])
}

pub open spec fn retained_cleanup_identity(left: RetainedCleanup<'_>, right: RetainedCleanup<'_>, result: bool) -> bool {
    result == retained_cleanup_equal(left, right)
}

}
