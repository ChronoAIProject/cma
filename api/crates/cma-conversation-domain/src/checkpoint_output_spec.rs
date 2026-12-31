use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn checkpoint_hex(scalar: char) -> bool {
    ('0' <= scalar && scalar <= '9') || ('a' <= scalar && scalar <= 'f') || ('A' <= scalar && scalar <= 'F')
}

pub open spec fn checkpoint_digest_rule(digest: &str, valid: bool) -> bool {
    valid == (digest.spec_bytes().len() == 64
        && forall |i: int| 0 <= i < digest@.len() ==> checkpoint_hex(#[trigger] digest@[i]))
}

pub open spec fn checkpoint_output_rule(conversation_id: &str, output: Option<CheckpointOutput<'_>>, valid: bool) -> bool {
    valid == (output matches Some(output) ==> {
        &&& output.conversation_id@ == conversation_id@
        &&& output.stream_id_valid && output.cursor != 0
        &&& checkpoint_digest_rule(output.digest, true)
    })
}

pub open spec fn checkpoint_accepted_rule(
    conversation_id: &str, output: Option<CheckpointOutput<'_>>, encoded_bytes: Option<usize>, accepted: bool,
) -> bool {
    accepted == (checkpoint_output_rule(conversation_id, output, true)
        && encoded_bytes is Some && encoded_bytes->0 <= 8_388_608)
}

}
