use cma_core_store::retained_provider_readback::{
    revive_forward_replay::revive_forward_readback_matches, source_rules::*,
};
use vstd::prelude::*;

verus! {

fn decode_permit(document: u8) -> (result: Result<u8, u8>)
    ensures result == if document == 11 { Ok(47) } else if document == 12 { Ok(48) } else { Err(31) },
{
    if document == 11 { Ok(47) } else if document == 12 { Ok(48) } else { Err(31) }
}

pub fn decoder_keeps_the_exact_readable_document_result() {
    proof {
        assert(decode_permit.ensures((11u8,), Ok(47u8)));
        assert(decode_permit.ensures((13u8,), Err(31u8)));
        assert(one_provider_answer(decode_permit, 11u8));
        assert(one_provider_answer(decode_permit, 13u8));
    }
    let missing = decode_forward_permit_observation(Err(9u8), 33u8, decode_permit);
    let corrupt = decode_forward_permit_observation(Ok::<_, u8>(13u8), 33u8, decode_permit);
    let exact = decode_forward_permit_observation(Ok::<_, u8>(11u8), 33u8, decode_permit);
    assert(missing == Err(33u8) && corrupt == Err(31u8) && exact == Ok(47u8)); // checks decoded_forward_provider_permit_result with retained_provider_source_client::decoder_keeps_the_exact_readable_document_result in retained_provider_readback::retained_forward_permit_binds_provider_authority
}

proof fn decoded_forward_provider_permit_has_one_answer<Document, Permit, DocumentError, Error, Decode>(
    document: Result<Document, DocumentError>, missing: &Error, decode: Decode,
    one: &Result<Permit, Error>, other: &Result<Permit, Error>,
)
    where Decode: FnOnce(Document) -> Result<Permit, Error>,
    requires
        document matches Ok(readable) ==> one_provider_answer(decode, readable),
        decoded_forward_provider_permit_result(document, missing, decode, one),
        decoded_forward_provider_permit_result(document, missing, decode, other),
    ensures *one == *other,
{
}

pub fn forward_replay_binds_two_readable_digests() {
    let expected = ("dispatch", "receipt");
    let exact = revive_forward_readback_matches::<u8, u8>((Ok("dispatch"), Ok("receipt")), expected);
    let missing_dispatch = revive_forward_readback_matches::<u8, u8>((Err(8), Ok("receipt")), expected);
    let missing_receipt = revive_forward_readback_matches::<u8, u8>((Ok("dispatch"), Err(9)), expected);
    let mismatched = revive_forward_readback_matches::<u8, u8>((Ok("dispatch"), Ok("other")), expected);
    assert(exact && !missing_dispatch && !missing_receipt && !mismatched); // checks revive_forward_readback_result with retained_provider_source_client::forward_replay_binds_two_readable_digests in revive_forward_replay::the_forward_replay_needs_both_scalar_digests
}

}
