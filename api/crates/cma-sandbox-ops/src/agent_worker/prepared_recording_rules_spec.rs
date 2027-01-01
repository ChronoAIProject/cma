verus! {

pub open spec fn prepared_recording_fields(row: &PreparedRecording<'_>)
    -> (Seq<char>, Seq<char>, u64, u64, u64, bool)
{
    (row.agent@, row.conversation@, row.generation, row.fence, row.nonce, row.inserted)
}

pub open spec fn prepared_recording_fence_rule(
    published: &PreparedRecording<'_>, expected: u64, allowed: bool,
) -> bool {
    allowed <==> published.fence == expected
}

pub open spec fn prepared_recording_readback_rule(
    original: &PreparedRecording<'_>, observed: Option<PreparedRecording<'_>>, allowed: bool,
) -> bool {
    allowed <==> observed is Some
        && prepared_recording_fields(original) == prepared_recording_fields(&observed.unwrap())
}

}
