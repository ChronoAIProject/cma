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

}
