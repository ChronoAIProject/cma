use cma_resource_execution_protocol::sender::SenderIdentityV1;

verus! {

pub fn check_authenticated_sender(presented: &SenderIdentityV1, authenticated: &SenderIdentityV1) {
    let actual = same_sender(presented, authenticated);
    let ghost observed = (
        opaque_id_text(&presented.boot),
        opaque_id_text(&presented.instance),
        digest_text(&presented.incarnation),
    );
    let ghost expected = (
        opaque_id_text(&authenticated.boot),
        opaque_id_text(&authenticated.instance),
        digest_text(&authenticated.incarnation),
    );
    assert(actual == (observed == expected)); // checks sender_identities_match with check_authenticated_sender in authenticated_sender_requires_exact_instance_incarnation_and_boot
}

proof fn sender_identity_examples(incarnation: Digest, instance: OpaqueId, boot: OpaqueId, changed: OpaqueId) {
    reveal_strlit(" Boot-β ");
    reveal_strlit("Boot-β");
    let sender = SenderIdentityV1 { instance, incarnation, boot };
    let other = SenderIdentityV1 { instance: sender.instance, incarnation: sender.incarnation, boot: changed };
    assert(sender_identities_match(&sender, &sender, true));
    if opaque_id_text(&sender.boot) == " Boot-β "@
        && opaque_id_text(&other.boot) == "Boot-β"@ {
        assert(opaque_id_text(&sender.boot) != opaque_id_text(&other.boot));
        assert(!sender_identities_match(&sender, &other, true));
    }
}

pub fn check_request_closing_order(
    protocol: u32,
    grant: Option<ClosingGrant<i64>>,
    binding: ClosingBinding<u32, i64>,
    request_authority: u32,
) {
    let channel_matches = |closing: u32| -> (matches: bool)
        ensures matches == (closing == request_authority),
    { closing == request_authority };
    let family_matches = |closing: i64, granted: i64| -> (matches: bool)
        ensures matches == (closing == granted),
    { closing == granted };
    let ghost invalid_grant = match &grant {
        Some(grant) => grant.policy_revision < grant.share_revision,
        None => false,
    };
    let ghost expected = if protocol != 1 {
        Err(ProtocolError::Unsupported)
    } else if invalid_grant {
        Err(ProtocolError::InvalidIdentity)
    } else {
        match (&grant, &binding) {
            (_, ClosingBinding::Channel { authority, watermark }) if *authority == request_authority => Ok(*watermark),
            (Some(grant), ClosingBinding::Share { family, watermark }) if grant.family == *family => Ok(*watermark),
            _ => Err(ProtocolError::EvidenceMismatch),
        }
    };
    let actual = check_request_closing(protocol, grant, binding, channel_matches, family_matches);
    assert(actual == expected); // checks request_closing_result with check_request_closing_order in request_contract
}

proof fn closing_revision_examples() {
    assert(revisions_valid(Some(ClosingGrant { family: 42i64, share_revision: 6, policy_revision: 6 })));
    assert(!revisions_valid(Some(ClosingGrant { family: 42i64, share_revision: 7, policy_revision: 6 })));
}

pub fn check_concrete_journal(journal: &EffectJournalV1) {
    let actual = journal.validate();
    let ghost permitted = 9_223_372_036_854_775_808 > (journal.high_water as int)
        && (journal.high_water as int) >= (journal.unresolved_count as int);
    let ghost expected = if permitted { Ok(()) } else { Err(ProtocolError::EvidenceMismatch) };
    assert(actual == expected); // checks effect_journal_validation with check_concrete_journal in effect_journal_checks_high_water_and_unresolved_count
}

proof fn concrete_journal_examples(digest: Digest) {
    let edge = EffectJournalV1 { high_water: 9_223_372_036_854_775_807, unresolved_count: 1, digest };
    let above = EffectJournalV1 { high_water: 9_223_372_036_854_775_808, unresolved_count: 1, digest };
    let tied = EffectJournalV1 { high_water: 1, unresolved_count: 1, digest };
    let count_above = EffectJournalV1 { high_water: 1, unresolved_count: 2, digest };
    assert(effect_journal_validation(&edge, Ok(())));
    assert(effect_journal_validation(&above, Err(ProtocolError::EvidenceMismatch)));
    assert(effect_journal_validation(&tied, Ok(())));
    assert(effect_journal_validation(&count_above, Err(ProtocolError::EvidenceMismatch)));
}

spec fn journal_tuple(journal: &EffectJournalV1) -> (Seq<char>, u32, u64) {
    (digest_text(&journal.digest), journal.unresolved_count, journal.high_water)
}

pub fn check_complete_journal(received: &EffectJournalV1, retained: &EffectJournalV1) {
    let actual = same_effect_journal(received, retained);
    assert(actual == (journal_tuple(received) == journal_tuple(retained))); // checks effect_journals_match with check_complete_journal in receipt_compares_complete_retained_journal
}

proof fn journal_digest_suffix_example(first: Digest, second: Digest) {
    reveal_strlit("1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef");
    reveal_strlit("1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcde0");
    let first = EffectJournalV1 { high_water: 12, unresolved_count: 2, digest: first };
    let second = EffectJournalV1 { high_water: 12, unresolved_count: 2, digest: second };
    assert(effect_journals_match(&first, &first, true));
    if digest_text(&first.digest) == "1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef"@
        && digest_text(&second.digest) == "1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcde0"@ {
        assert(digest_text(&first.digest)[63] != digest_text(&second.digest)[63]);
        assert(!effect_journals_match(&first, &second, true));
    }
}

pub fn check_receipt_refusal_order<'a>(
    receipt: &ReceiptEvidence<'a, ProtocolResult<Generation>>,
    barrier: Generation,
    retained: &EffectJournalV1,
) {
    let validate_request = |request: &'a ProtocolResult<Generation>| -> (checked: ProtocolResult<Generation>)
        ensures checked == *request,
    { *request };
    let actual = check_stop_receipt(receipt, barrier, retained, validate_request);
    let ghost expected = if receipt.protocol == 1 {
        match *receipt.request {
            Err(error) => Err(error),
            Ok(watermark) => {
                let journal = receipt.effects;
                let accepted = journal.high_water < 0x8000_0000_0000_0000
                    && (journal.unresolved_count as int) <= (journal.high_water as int)
                    && (number(receipt.durable_watermark), number(receipt.barrier_sequence))
                        == (number(watermark), number(barrier))
                    && (number(receipt.stop_sequence) as int) - number(barrier) >= 1
                    && receipt.submitters_closed
                    && journal_tuple(journal) == journal_tuple(retained);
                if accepted { Ok(()) } else { Err(ProtocolError::EvidenceMismatch) }
            },
        }
    } else {
        Err(ProtocolError::Unsupported)
    };
    assert(actual == expected); // checks stop_receipt_result with check_receipt_refusal_order in receipt_refusal_order_preserves_request_result
}

proof fn receipt_fence_examples(watermark: Generation, barrier: Generation, stop: Generation, digest: Digest)
    requires number(watermark) == 7, number(barrier) == 21, number(stop) == 22,
{
    let journal = EffectJournalV1 { high_water: 1, unresolved_count: 1, digest };
    let receipt = ReceiptEvidence {
        protocol: 1, request: &12u64, durable_watermark: watermark, barrier_sequence: barrier,
        stop_sequence: stop, submitters_closed: true, effects: &journal,
    };
    let tied = ReceiptEvidence {
        protocol: 1, request: &12u64, durable_watermark: watermark, barrier_sequence: barrier,
        stop_sequence: barrier, submitters_closed: true, effects: &journal,
    };
    assert(stop_receipt_after_request(&receipt, barrier, &journal, watermark, Ok(())));
    assert(!stop_receipt_after_request(&tied, barrier, &journal, watermark, Ok(())));
    assert(stop_receipt_after_request(&tied, barrier, &journal, watermark, Err(ProtocolError::EvidenceMismatch)));
}

pub fn check_exact_receipt_replay<'a>(
    receipt: &ReceiptEvidence<'a, u64>, original: &ReceiptEvidence<'a, u64>,
) {
    let compare_request = |request: &'a u64, retained: &'a u64| -> (equal: bool)
        ensures equal == (*retained == *request),
    { *request == *retained };
    let actual = same_stop_receipt(receipt, original, compare_request);
    let ghost observed = (
        receipt.protocol, *receipt.request, number(receipt.durable_watermark), number(receipt.barrier_sequence),
        number(receipt.stop_sequence), receipt.submitters_closed, journal_tuple(receipt.effects),
    );
    let ghost retained = (
        original.protocol, *original.request, number(original.durable_watermark), number(original.barrier_sequence),
        number(original.stop_sequence), original.submitters_closed, journal_tuple(original.effects),
    );
    assert(actual == (observed == retained)); // checks stop_receipts_match with check_exact_receipt_replay in replay_contract
}

proof fn replay_still_compares_invalid_evidence(sequence: Generation, digest: Digest) {
    let invalid_journal = EffectJournalV1 { high_water: 0, unresolved_count: 1, digest };
    let receipt = ReceiptEvidence {
        protocol: 2, request: &12u64, durable_watermark: sequence, barrier_sequence: sequence,
        stop_sequence: sequence, submitters_closed: false, effects: &invalid_journal,
    };
    let changed_journal = EffectJournalV1 { high_water: 0, unresolved_count: 2, digest };
    let changed = ReceiptEvidence {
        protocol: 2, request: &12u64, durable_watermark: sequence, barrier_sequence: sequence,
        stop_sequence: sequence, submitters_closed: false, effects: &changed_journal,
    };
    assert(same_receipt_evidence(&receipt, &receipt));
    assert(!same_receipt_evidence(&receipt, &changed));
}

}
