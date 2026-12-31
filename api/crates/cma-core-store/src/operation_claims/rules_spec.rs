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

    pub open spec fn claim_time_elapsed_rule(deadline_ms: i64, observed_ns: i128, elapsed: bool) -> bool {
        elapsed <==> (deadline_ms as int) * 1_000_000 <= observed_ns as int
    }

    pub open spec fn reservation_decision_rule<O>(
        stored: Option<ReservationEvidence<'_, O>>, fingerprint: &[u8], observed_ns: i128,
        decision: ReservationDecision<O>,
    ) -> bool {
        let completed = stored matches Some(row) && row.outcome is Some;
        let expires = completed && (match stored->0.expires_at_ms {
            Some(at) => (at as int) * 1_000_000 <= observed_ns as int,
            None => false,
        });
        let in_use = stored is Some && !expires;
        let has_width = in_use && stored->0.fingerprint@.len() == 32;
        let exact = has_width && stored->0.fingerprint@ == fingerprint@;
        let unfinished = exact && !completed;
        let recovering = unfinished && stored->0.recovery_required;
        let fresh = unfinished && (match stored->0.lease_expires_at_ms {
            Some(until) => (observed_ns as int) < (until as int) * 1_000_000,
            None => false,
        });
        &&& (decision is RetryMissing) <==> stored is None
        &&& (decision is ExpireCompleted) <==> expires
        &&& (decision is MalformedFingerprint) <==> in_use && !has_width
        &&& (match decision {
            ReservationDecision::MalformedFingerprint { width } => width == stored->0.fingerprint@.len(),
            _ => true,
        })
        &&& (decision is ChangedFingerprint) <==> has_width && !exact
        &&& (decision is Complete) <==> exact && completed
        &&& (match decision {
            ReservationDecision::Complete(bytes) => bytes == stored->0.outcome->0,
            _ => true,
        })
        &&& (decision is RecoveryRequired) <==> recovering
        &&& (decision is Pending) <==> unfinished && !recovering && fresh
        &&& (decision is FenceForRecovery) <==> unfinished && !recovering && !fresh
    }
}
