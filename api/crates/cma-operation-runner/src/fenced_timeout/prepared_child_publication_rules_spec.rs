verus! {

pub open spec fn prepared_attachment_result<S>(
    runtime: Option<PreparedAttachmentInput<'_, S>>, generation: Option<u64>,
    result: Option<PreparedAttachment<'_, S>>,
) -> bool {
    let admitted = (runtime, generation) matches (Some(original), Some(number))
        && 0 < number <= i64::MAX as u64 && original.bound_generation == Some(number)
        && original.boot is Some && original.authority <= i64::MAX as u64;
    &&& (result is Some <==> admitted)
    &&& (result matches Some(attachment) ==> {
        let original = runtime->0;
        &&& attachment.runtime@ == original.runtime@
        &&& attachment.generation as int == (generation->0) as int
        &&& attachment.boot@ == (original.boot->0)@
        &&& attachment.operation@ == original.operation@
        &&& attachment.authority as int == original.authority as int
        &&& attachment.conversation@ == original.conversation@
        &&& attachment.stream == original.stream
    })
}

#[verifier::prophetic]
pub open spec fn prepared_agent_profile_one_answer<'a, P, F: FnOnce(&'a P, &'a P) -> bool>(
    observed: PreparedAgentProfile<'a, P>, same: F,
) -> bool {
    observed matches PreparedAgentProfile::Snapshot { admitted, retained } ==> {
        &&& same.requires((admitted, retained))
        &&& exists |answer: bool| #[trigger] same.ensures((admitted, retained), answer)
        &&& forall |left: bool, right: bool|
            #[trigger] same.ensures((admitted, retained), left)
                && #[trigger] same.ensures((admitted, retained), right) ==> left == right
    }
}

#[verifier::prophetic]
pub open spec fn prepared_agent_profile_result<'a, P, F: FnOnce(&'a P, &'a P) -> bool>(
    observed: PreparedAgentProfile<'a, P>, same: F, step: PreparedAgentProfileStep,
) -> bool {
    match observed {
        PreparedAgentProfile::Snapshot { admitted, retained } => {
            let exact = exists |answer: bool| #[trigger] same.ensures((admitted, retained), answer) && answer;
            &&& (step is ReadAgent || step is CheckDigest)
            &&& (step is ReadAgent <==> exact)
        },
        PreparedAgentProfile::Digest { recorded, computed } => {
            &&& (step is Conflict <==> recorded@ == computed@)
            &&& (step is Corrupt <==> recorded@ != computed@)
        },
    }
}

}
