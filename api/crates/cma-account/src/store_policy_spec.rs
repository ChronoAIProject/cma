verus! {

pub open spec fn receipt_lease_rule(expected_token: Option<&str>, current_fence: Option<u64>, proposed: Option<ReceiptLeaseIdentity<'_>>, result: bool) -> bool {
    result <==> proposed.is_none()
        || (proposed.is_some() && expected_token.is_some()
            && expected_token->Some_0@ == proposed->Some_0.token@
            && current_fence == Some(proposed->Some_0.fence))
}

pub open spec fn receipt_event_at(id: &str, previous: u64, index: int, event: ReceiptAuditIdentity<'_>) -> bool {
    event.deletion_id@ == id@ && event.sequence as int == previous as int + index + 1
}

pub open spec fn receipt_audit_sequence_rule(id: &str, previous: u64, next: u64, events: Seq<ReceiptAuditIdentity<'_>>, result: bool) -> bool {
    result <==> next as int == previous as int + events.len()
        && (forall|i: int| 0 <= i < events.len() ==> receipt_event_at(id, previous, i, #[trigger] events[i]))
}

pub open spec fn receipt_reuse_rule<T>(replayed: Option<T>, active: Option<T>, result: Option<T>) -> bool {
    &&& (replayed.is_some() ==> result == replayed)
    &&& (replayed.is_none() ==> result == active)
}

pub open spec fn receipt_header_rule<I>(schema: Option<i64>, expected: i64, id: Option<I>, result: ReceiptHeader<I>) -> bool {
    match result {
        ReceiptHeader::UnsupportedSchema => schema != Some(expected),
        ReceiptHeader::MissingIdentity => schema == Some(expected) && id.is_none(),
        ReceiptHeader::Decode(identity) => schema == Some(expected) && id == Some(identity),
    }
}

pub open spec fn replay_key_projection_rule(observed: Seq<Option<&str>>, result: Option<Vec<String>>) -> bool {
    match result {
        None => exists|i: int| 0 <= i < observed.len() && (#[trigger] observed[i]).is_none(),
        Some(keys) => keys@.len() == observed.len()
            && forall|i: int| 0 <= i < observed.len() ==> (#[trigger] observed[i]).is_some()
                && keys@[i]@ == observed[i]->Some_0@,
    }
}

pub open spec fn receipt_write_authority_rule(claimed: bool, stored: Option<&str>, presented: Option<&str>, result: bool) -> bool {
    result <==> claimed || (stored.is_none() && presented.is_none())
        || (stored.is_some() && presented.is_some() && stored->Some_0@ == presented->Some_0@)
}

pub open spec fn receipt_lease_time_rule(running: bool, before_expiry: Option<bool>, result: ReceiptLeaseTime) -> bool {
    &&& (result == ReceiptLeaseTime::Malformed <==> before_expiry.is_none())
    &&& (result == ReceiptLeaseTime::Live <==> running && before_expiry == Some(true))
    &&& (result == ReceiptLeaseTime::Stale <==> before_expiry.is_some() && (!running || before_expiry == Some(false)))
}

pub open spec fn receipt_readback_rule<P>(record_matches: bool, expected: Option<P>, result: ReceiptReadback<P>) -> bool {
    match result {
        ReceiptReadback::Different => !record_matches,
        ReceiptReadback::ExactWithoutProgress => record_matches && expected.is_none(),
        ReceiptReadback::ReadProgress(progress) => record_matches && expected == Some(progress),
    }
}

pub open spec fn receipt_rank_rule(
    active: bool,
    requested: &str,
    id: &str,
    result: (bool, &str, &str),
) -> bool {
    &&& result.0 == active
    &&& result.1@ == requested@
    &&& result.2@ == id@
}

pub open spec fn receipt_decode_rule<T>(observed: Option<(T, bool)>, result: DecodedReceipt<T>) -> bool {
    match result {
        DecodedReceipt::Malformed => observed.is_none(),
        DecodedReceipt::InconsistentIdentity => observed.is_some() && !observed->Some_0.1,
        DecodedReceipt::Read(receipt) => observed == Some((receipt, true)),
    }
}

pub open spec fn receipt_envelope_rule(
    id: &str,
    schema: i64,
    keys: &[String],
    expiry: Option<&str>,
    result: ReceiptEnvelope<'_>,
) -> bool {
    &&& result.id@ == id@
    &&& result.schema_version == schema
    &&& result.request_keys@ =~= keys@
    &&& result.expiry == expiry
}

pub open spec fn receipt_lookup_rule(owner: &str, stored: &str, active: bool, active_only: bool, result: bool) -> bool {
    !result <==> owner@ != stored@ || (active_only && !active)
}

pub open spec fn receipt_write_evidence_rule<C, T>(
    completed: bool,
    checkpoint: Option<C>,
    committed_at: Option<T>,
    result: ReceiptWriteEvidence<C, T>,
) -> bool {
    match result {
        ReceiptWriteEvidence::NoCheckpoint => !completed && checkpoint.is_none(),
        ReceiptWriteEvidence::SaveProgress(payload) => !completed && checkpoint == Some(payload),
        ReceiptWriteEvidence::ValidateCompletion { checkpoint: evidence, committed_at: observed } =>
            completed && checkpoint == Some(evidence) && committed_at == Some(observed),
        ReceiptWriteEvidence::InvalidCompletion => completed && (checkpoint.is_none() || committed_at.is_none()),
    }
}



pub open spec fn receipt_readback_evidence_rule<C, T>(
    completed: bool,
    checkpoint: Option<C>,
    time: Option<T>,
    result: ReceiptReadbackEvidence<C, T>,
) -> bool {
    match result {
        ReceiptReadbackEvidence::Ordinary(progress) => !completed && checkpoint == progress,
        ReceiptReadbackEvidence::Completed { checkpoint: evidence, committed_at } =>
            completed && checkpoint == Some(evidence) && time == Some(committed_at),
        ReceiptReadbackEvidence::MissingCheckpoint => completed && checkpoint.is_none(),
        ReceiptReadbackEvidence::MissingCompletionTime(evidence) =>
            completed && checkpoint == Some(evidence) && time.is_none(),
    }
}

}
