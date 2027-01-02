use cma_core_store::retained_provider_readback::{
    revive_forward_replay::revive_forward_readback_matches, rules::LossRollbackEvidence, source_rules::*,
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

fn unlaunched(values: (u8, u8)) -> (answer: Result<bool, u8>)
    ensures if values.1 == 8 { answer == Err(53) }
        else { answer matches Ok(accepted) && accepted == (values == (7, 9)) },
{
    if values.1 == 8 { Err(53) } else { Ok(values.0 == 7 && values.1 == 9) }
}

fn decode_rollback_dispatch(dispatch: u8) -> (decoded: Result<u8, u8>)
    ensures decoded == if dispatch == 30 { Ok(40) } else { Err(14) },
{
    if dispatch == 30 { Ok(40) } else { Err(14) }
}

fn decode_rollback_permit(permit: u8) -> (decoded: Result<u8, u8>)
    ensures decoded == if permit == 50 { Ok(60) } else { Err(29) },
{
    if permit == 50 { Ok(60) } else { Err(29) }
}

fn accepted_rollback(values: (u8, u8, u8, u8)) -> (accepted: bool)
    ensures accepted == (values == (7, 9, 40, 60)),
{
    values.0 == 7 && values.1 == 9 && values.2 == 40 && values.3 == 60
}

pub fn rollback_keeps_first_error_and_original_evidence() {
    proof {
        assert(unlaunched.ensures(((7u8, 9u8),), Ok(true)));
        assert(unlaunched.ensures(((7u8, 8u8),), Err(53u8)));
        assert(decode_rollback_dispatch.ensures((30u8,), Ok(40u8)));
        assert(decode_rollback_dispatch.ensures((31u8,), Err(14u8)));
        assert(decode_rollback_permit.ensures((50u8,), Ok(60u8)));
        assert(decode_rollback_permit.ensures((51u8,), Err(29u8)));
        assert(accepted_rollback.ensures(((7u8, 9u8, 40u8, 60u8),), true));
        assert(one_provider_answer(unlaunched, (7u8, 9u8)));
        assert(one_provider_answer(unlaunched, (7u8, 8u8)));
        assert(one_provider_answer(decode_rollback_dispatch, 30u8));
        assert(one_provider_answer(decode_rollback_dispatch, 31u8));
        assert(one_provider_answer(decode_rollback_permit, 50u8));
        assert(one_provider_answer(decode_rollback_permit, 51u8));
        assert(one_provider_answer(accepted_rollback, (7u8, 9u8, 40u8, 60u8)));
    }
    use LossRollbackEvidence::*;
    let incomplete = qualify_settled_loss_rollback(Incomplete, unlaunched, decode_rollback_dispatch, decode_rollback_permit, accepted_rollback);
    let untouched = qualify_settled_loss_rollback(Unlaunched { source: 7, home: 9 }, unlaunched, decode_rollback_dispatch, decode_rollback_permit, accepted_rollback);
    let bad_text = qualify_settled_loss_rollback(Unlaunched { source: 7, home: 8 }, unlaunched, decode_rollback_dispatch, decode_rollback_permit, accepted_rollback);
    let bad_dispatch = qualify_settled_loss_rollback(Dispatched { source: 7, home: 9, dispatch: 31, permit: 51 },
        unlaunched, decode_rollback_dispatch, decode_rollback_permit, accepted_rollback);
    let bad_permit = qualify_settled_loss_rollback(Dispatched { source: 7, home: 9, dispatch: 30, permit: 51 },
        unlaunched, decode_rollback_dispatch, decode_rollback_permit, accepted_rollback);
    let accepted = qualify_settled_loss_rollback(Dispatched { source: 7, home: 9, dispatch: 30, permit: 50 },
        unlaunched, decode_rollback_dispatch, decode_rollback_permit, accepted_rollback);
    assert(incomplete == Ok(false) && untouched == Ok(true) && bad_text == Err(53u8) && bad_dispatch == Err(14u8) && bad_permit == Err(29u8) && accepted == Ok(true)); // checks settled_rollback_result with retained_provider_source_client::rollback_keeps_first_error_and_original_evidence in retained_provider_readback::settled_loss_rollback_decodes_dispatch_before_permit
}

proof fn settled_rollback_has_one_answer<Source, Home, Dispatch, Permit, D, P, Error, Read, DecodeD, DecodeP, Compare>(
    evidence: LossRollbackEvidence<Source, Home, Dispatch, Permit>, unlaunched: Read,
    decode_dispatch: DecodeD, decode_permit: DecodeP, compare: Compare,
    one: &Result<bool, Error>, other: &Result<bool, Error>,
)
    where Read: FnOnce((Source, Home)) -> Result<bool, Error>,
          DecodeD: FnOnce(Dispatch) -> Result<D, Error>,
          DecodeP: FnOnce(Permit) -> Result<P, Error>,
          Compare: FnOnce((Source, Home, D, P)) -> bool,
    requires
        settled_rollback_questions(evidence, unlaunched, decode_dispatch, decode_permit, compare),
        settled_rollback_result(evidence, unlaunched, decode_dispatch, decode_permit, compare, one),
        settled_rollback_result(evidence, unlaunched, decode_dispatch, decode_permit, compare, other),
    ensures *one == *other,
{
}

}
