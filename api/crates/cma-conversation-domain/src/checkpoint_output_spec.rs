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

/// A valid output reaches the encoder, which answers with a size or an encoding refusal.
#[verifier::prophetic]
pub open spec fn checkpoint_encoder_has_one_answer<Encode: FnOnce() -> Option<usize>>(
    conversation_id: &str, output: Option<CheckpointOutput<'_>>, encoded_bytes: Encode,
) -> bool {
    checkpoint_output_holds(conversation_id, output) ==> {
        &&& encoded_bytes.requires(())
        &&& exists |answer: Option<usize>| #[trigger] encoded_bytes.ensures((), answer)
        &&& forall |first: Option<usize>, second: Option<usize>|
            #[trigger] encoded_bytes.ensures((), first) && #[trigger] encoded_bytes.ensures((), second)
                ==> first == second
    }
}

/// `encoded_bytes` returns the length of the encoding, or nothing when the checkpoint can't be encoded.
#[verifier::prophetic]
pub open spec fn checkpoint_accepted_rule<Encode: FnOnce() -> Option<usize>>(
    conversation_id: &str, output: Option<CheckpointOutput<'_>>, encoded_bytes: Encode, accepted: bool,
) -> bool {
    if checkpoint_output_rule(conversation_id, output, true) {
        exists |bytes: Option<usize>| #[trigger] encoded_bytes.ensures((), bytes)
            && accepted == (bytes is Some && bytes->0 <= 8_388_608)
    } else {
        !accepted
    }
}

pub open spec fn checkpoint_output_holds(conversation_id: &str, output: Option<CheckpointOutput<'_>>) -> bool {
    checkpoint_output_rule(conversation_id, output, true)
}

}
