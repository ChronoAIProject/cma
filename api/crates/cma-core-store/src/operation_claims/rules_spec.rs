verus! {
    pub open spec fn outcome_bytes_rule(left: &[u8], right: &[u8], equal: bool) -> bool {
        equal == (left@ == right@)
    }

    pub open spec fn completion_replay_rule(
        stored: Option<CompletionEvidence<'_>>, owner: &str, fingerprint: &[u8],
        outcome: &[u8], result: CompletionReplay,
    ) -> bool {
        let original_owner = stored matches Some(row) && row.owner matches Some(id) && id@ == owner@;
        let canonical_fingerprint = stored matches Some(row) && row.fingerprint@.len() == 32;
        let original_fingerprint = canonical_fingerprint && stored->0.fingerprint@ == fingerprint@;
        let recorded = stored matches Some(row) && row.outcome is Some;
        let same_outcome = stored matches Some(row) && row.outcome matches Some(bytes) && bytes@ == outcome@;
        &&& (result is Missing) <==> stored is None
        &&& (result is Replaced) <==> stored is Some && !original_owner
        &&& (result is MalformedFingerprint) <==> original_owner && !canonical_fingerprint
        &&& (match result {
            CompletionReplay::MalformedFingerprint { width } => width == stored->0.fingerprint@.len(),
            _ => true,
        })
        &&& (result is ChangedFingerprint) <==> original_owner && canonical_fingerprint && !original_fingerprint
        &&& (result is Unfinished) <==> original_owner && original_fingerprint && !recorded
        &&& (result is DifferentOutcome) <==> original_owner && original_fingerprint && recorded && !same_outcome
        &&& (result is Confirmed) <==> original_owner && original_fingerprint && same_outcome
    }
}
