use super::super::effect_journal::{effect_journal_validation, effect_journals_match};
use super::super::rules::{
    closing_binding_result, closing_comparisons_available, closing_result, ClosingBinding,
};
use super::super::{digest_text, number, opaque_id_text, ProtocolError};

verus! {

pub open spec fn sender_identities_match(
    presented: &SenderIdentityV1, authenticated: &SenderIdentityV1, matches: bool,
) -> bool {
    matches == (opaque_id_text(&presented.instance) == opaque_id_text(&authenticated.instance)
        && digest_text(&presented.incarnation) == digest_text(&authenticated.incarnation)
        && opaque_id_text(&presented.boot) == opaque_id_text(&authenticated.boot))
}

pub open spec fn granted_family<S>(grant: Option<ClosingGrant<S>>) -> Option<S> {
    match grant {
        None => None,
        Some(grant) => Some(grant.family),
    }
}

pub open spec fn revisions_valid<S>(grant: Option<ClosingGrant<S>>) -> bool {
    match grant {
        None => true,
        Some(grant) => grant.policy_revision >= grant.share_revision,
    }
}

#[verifier::prophetic]
pub open spec fn request_closing_result<C, S, FC: FnOnce(C) -> bool, FS: FnOnce(S, S) -> bool>(
    protocol: u32, grant: Option<ClosingGrant<S>>, binding: ClosingBinding<C, S>,
    channel_matches: FC, family_matches: FS, result: ProtocolResult<Generation>,
) -> bool {
    if protocol != 1 {
        result == Err(ProtocolError::Unsupported)
    } else if !revisions_valid(grant) {
        result == Err(ProtocolError::InvalidIdentity)
    } else {
        exists|selected: Option<(bool, Generation)>| {
            &&& #[trigger] closing_binding_result(
                binding, granted_family(grant), channel_matches, family_matches, selected,
            )
            &&& closing_result(selected, result)
        }
    }
}

pub open spec fn stop_receipt_after_request<R>(
    receipt: &ReceiptEvidence<'_, R>, barrier: Generation, effects: &EffectJournalV1, closing: Generation,
    result: ProtocolResult<()>,
) -> bool {
    let mismatch = Err(ProtocolError::EvidenceMismatch);
    if !effect_journal_validation(receipt.effects, Ok(())) {
        result == mismatch
    } else if number(receipt.durable_watermark) != number(closing)
        || number(receipt.barrier_sequence) != number(barrier)
        || number(receipt.stop_sequence) <= number(barrier)
        || !receipt.submitters_closed {
        result == mismatch
    } else if effect_journals_match(receipt.effects, effects, true) {
        result == Ok(())
    } else {
        result == mismatch
    }
}

#[verifier::prophetic]
pub open spec fn stop_receipt_result<'a, R, F: FnOnce(&'a R) -> ProtocolResult<Generation>>(
    receipt: &ReceiptEvidence<'a, R>, barrier: Generation, effects: &EffectJournalV1, check_request: F,
    result: ProtocolResult<()>,
) -> bool {
    if receipt.protocol != 1 {
        result == Err(ProtocolError::Unsupported)
    } else {
        exists|request: ProtocolResult<Generation>| #[trigger] check_request.ensures((receipt.request,), request)
            && match request {
                Err(error) => result == Err(error),
                Ok(closing) => stop_receipt_after_request(receipt, barrier, effects, closing, result),
            }
    }
}

pub open spec fn same_receipt_evidence<R>(
    receipt: &ReceiptEvidence<'_, R>, original: &ReceiptEvidence<'_, R>,
) -> bool {
    number(receipt.durable_watermark) == number(original.durable_watermark)
        && number(receipt.barrier_sequence) == number(original.barrier_sequence)
        && number(receipt.stop_sequence) == number(original.stop_sequence)
        && receipt.submitters_closed == original.submitters_closed
        && effect_journals_match(receipt.effects, original.effects, true)
}

#[verifier::prophetic]
pub open spec fn stop_receipts_match<'a, R, F: FnOnce(&'a R, &'a R) -> bool>(
    receipt: &ReceiptEvidence<'a, R>, original: &ReceiptEvidence<'a, R>, same_request: F, matches: bool,
) -> bool {
    if receipt.protocol != original.protocol {
        !matches
    } else {
        exists|same: bool| #[trigger] same_request.ensures((receipt.request, original.request), same)
            && matches == (same && same_receipt_evidence(receipt, original))
    }
}

}
