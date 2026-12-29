use super::super::{effect_journal::same_effect_journal, rules, version};
use super::{EffectJournalV1, Generation, ProtocolResult, SenderIdentityV1};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("decisions_spec.rs");

// Rule — Match the complete instance, incarnation and boot of the authenticated sender.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sender_identities_match(presented, authenticated, result)))]
pub fn same_sender(presented: &SenderIdentityV1, authenticated: &SenderIdentityV1) -> bool {
    let SenderIdentityV1 {
        instance,
        incarnation,
        boot,
    } = presented;
    let SenderIdentityV1 {
        instance: authenticated_instance,
        incarnation: authenticated_incarnation,
        boot: authenticated_boot,
    } = authenticated;
    instance.as_str() == authenticated_instance.as_str()
        && incarnation.as_str() == authenticated_incarnation.as_str()
        && boot.as_str() == authenticated_boot.as_str()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClosingGrant<S> {
    pub family: S,
    pub share_revision: u64,
    pub policy_revision: u64,
}

// Rule — Check the version, any grant revisions and the closing binding in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires protocol == 1 && revisions_valid(grant) ==> closing_comparisons_available(binding, granted_family(grant), channel_matches, family_matches), ensures request_closing_result(protocol, grant, binding, channel_matches, family_matches, result)))]
pub fn check_request_closing<C, S, FC, FS>(
    protocol: u32,
    grant: Option<ClosingGrant<S>>,
    binding: rules::ClosingBinding<C, S>,
    channel_matches: FC,
    family_matches: FS,
) -> ProtocolResult<Generation>
where
    FC: FnOnce(C) -> bool,
    FS: FnOnce(S, S) -> bool,
{
    version(protocol)?;
    let granted_family = match grant {
        None => None,
        Some(grant) => {
            rules::check_share_revision(grant.share_revision, grant.policy_revision)?;
            Some(grant.family)
        }
    };
    let selected =
        rules::select_closing_binding(binding, granted_family, channel_matches, family_matches);
    rules::choose_watermark(selected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiptEvidence<'a, R> {
    pub protocol: u32,
    pub request: &'a R,
    pub durable_watermark: Generation,
    pub barrier_sequence: Generation,
    pub stop_sequence: Generation,
    pub submitters_closed: bool,
    pub effects: &'a EffectJournalV1,
}

// Rule — Check receipt version, nested request, journal bounds, fence and whole journal equality in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires receipt.protocol == 1 ==> check_request.requires((receipt.request,)), ensures stop_receipt_result(receipt, barrier_sequence, effects, check_request, result)))]
pub fn check_stop_receipt<'a, R>(
    receipt: &ReceiptEvidence<'a, R>,
    barrier_sequence: Generation,
    effects: &EffectJournalV1,
    check_request: impl FnOnce(&'a R) -> ProtocolResult<Generation>,
) -> ProtocolResult<()> {
    version(receipt.protocol)?;
    let watermark = check_request(receipt.request)?;
    receipt.effects.validate()?;
    rules::check_receipt_fence(
        receipt.durable_watermark.get(),
        watermark.get(),
        receipt.barrier_sequence.get(),
        barrier_sequence.get(),
        receipt.stop_sequence.get(),
        receipt.submitters_closed,
    )?;
    rules::check_evidence(same_effect_journal(receipt.effects, effects))
}

// Rule — Replay equality requires every scalar, the complete request and the complete journal to match.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires receipt.protocol == original.protocol ==> same_request.requires((receipt.request, original.request)), ensures stop_receipts_match(receipt, original, same_request, result)))]
pub fn same_stop_receipt<'a, R>(
    receipt: &ReceiptEvidence<'a, R>,
    original: &ReceiptEvidence<'a, R>,
    same_request: impl FnOnce(&'a R, &'a R) -> bool,
) -> bool {
    receipt.protocol == original.protocol
        && same_request(receipt.request, original.request)
        && receipt.durable_watermark.get() == original.durable_watermark.get()
        && receipt.barrier_sequence.get() == original.barrier_sequence.get()
        && receipt.stop_sequence.get() == original.stop_sequence.get()
        && receipt.submitters_closed == original.submitters_closed
        && same_effect_journal(receipt.effects, original.effects)
}
