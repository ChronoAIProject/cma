verus! {
    pub open spec fn reservation_attempts_rule(attempts: &Range<usize>) -> bool {
        attempts.start == 0 && attempts.end == 3
    }

    pub open spec fn reservation_reply_rule(
        original: Result<(OperationReservation, bool), StoreError>,
        reply: Result<OperationReservation, StoreError>,
    ) -> bool {
        &&& (reply is Ok) <==> original is Ok
        &&& (original is Ok) ==> reply->Ok_0 == original->Ok_0.0
        &&& (original is Err) ==> reply->Err_0 == original->Err_0
    }

    pub open spec fn folded_command_claim_rule(enabled: bool) -> bool {
        enabled
    }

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

    pub open spec fn operation_schema_rule(observed: i64, accepted: bool) -> bool {
        accepted <==> observed == 1
    }

    pub open spec fn single_write_duplicate_rule(code: Option<i32>, duplicate: bool) -> bool {
        duplicate <==> code == Some(11_000)
    }

    pub open spec fn completion_write_rule<T, O>(
        scope: ClaimScope<'_>, claim_id: &str, fingerprint: &[u8; 32],
        outcome: O, expires_at: Option<T>, write: &Option<CompletionWrite<'_, T, O>>,
    ) -> bool {
        &&& (write.is_some() <==> expires_at.is_some())
        &&& (match write {
            None => true,
            Some(record) => {
                &&& record.scope_path@ == "_id"@
                &&& record.scope == scope
                &&& (record.schema_path@, record.schema) == ("document_schema_version"@, 1)
                &&& (record.owner_path@, record.claim_id@) == ("claim_id"@, claim_id@)
                &&& record.fingerprint_path@ == "fingerprint"@ && record.fingerprint == fingerprint
                &&& record.outcome_path@ == "outcome"@ && record.outcome == outcome
                &&& record.recovery_path@ == "recovery_required"@ && !record.recovery_required
                &&& record.expiry_path@ == "expires_at"@ && Some(record.expires_at) == expires_at
            },
        })
    }

    pub open spec fn claim_selector_rule<T>(
        scope: ClaimScope<'_>, request: ClaimSelectorRequest<'_, T>, result: &ClaimSelector<'_, T>,
    ) -> bool {
        &&& result.scope_path@ == "_id"@ && result.scope == scope
        &&& (result.schema_path@, result.schema) == ("document_schema_version"@, 1)
        &&& (match result.predicate {
            ClaimSelection::Held => request is Held,
            ClaimSelection::Expire { outcome_path, outcome_type, expiry_path, before_or_at, now } => {
                &&& request matches ClaimSelectorRequest::Expire { now: original }
                &&& original == now
                &&& (outcome_path@, outcome_type@, expiry_path@, before_or_at@)
                    == ("outcome"@, "binData"@, "expires_at"@, "$lte"@)
            },
            ClaimSelection::Recover { fingerprint_path, fingerprint, outcome_path, recovery_path, lease_path, before_or_at, now } => {
                &&& request matches ClaimSelectorRequest::Recover { fingerprint: original, now: observed }
                &&& fingerprint == original && now == observed
                &&& (fingerprint_path@, outcome_path@, recovery_path@, lease_path@, before_or_at@)
                    == ("fingerprint"@, "outcome"@, "recovery_required"@, "lease_expires_at"@, "$lte"@)
            },
        })
    }

    pub open spec fn folded_claim_decision_rule<O>(
        stored: FoldedClaimEvidence<'_, O>, fingerprint: &[u8], observed_ns: i128,
        decision: FoldedClaimDecision<O>,
    ) -> bool {
        let completed = stored.outcome is Stored;
        let expired = completed && (match stored.expires_at_ms {
            Some(at) => (at as int) * 1_000_000 <= observed_ns as int,
            None => false,
        });
        let usable = stored.schema == Some(1i64) && !(stored.outcome is Unreadable) && !expired
            && stored.fingerprint is Some && stored.fingerprint->0@.len() == 32;
        let exact = usable && stored.fingerprint->0@ == fingerprint@;
        &&& (decision is Replay) <==> exact && completed
        &&& (match decision {
            FoldedClaimDecision::Replay(bytes) => stored.outcome == FoldedOutcome::Stored(bytes),
            _ => true,
        })
        &&& (decision is FingerprintMismatch) <==> usable && !exact
        &&& (decision is Fallback) <==> !usable || (exact && !completed)
    }

    pub open spec fn committed_claim_selector_rule(
        scope: ClaimScope<'_>, claim_id: &str, result: &CommittedClaimSelector<'_>,
    ) -> bool {
        &&& result.scope_path@ == "_id"@ && result.scope == scope
        &&& (result.schema_path@, result.schema) == ("document_schema_version"@, 1)
        &&& (result.owner_path@, result.claim_id@) == ("claim_id"@, claim_id@)
        &&& (result.outcome_path@, result.outcome_type@) == ("outcome"@, "binData"@)
    }

    pub open spec fn claim_insert_collision_rule(unknown: bool, duplicate: bool, collided: bool) -> bool {
        collided == (duplicate && !unknown)
    }

    pub open spec fn epoch_offset_rule(distance: Result<(u64, u32), (u64, u32)>, offset: i128) -> bool {
        match distance {
            Ok(after) => offset as int == after.0 as int * 1_000_000_000 + after.1 as int,
            Err(before) => offset as int == -(before.0 as int * 1_000_000_000 + before.1 as int),
        }
    }

    pub open spec fn outcome_expiry_rule(expiry: OutcomeExpiry) -> bool {
        &&& expiry.key.0@ == "expires_at"@ && expiry.key.1 == 1
        &&& expiry.outcome.0@ == "outcome"@
        &&& expiry.outcome.1@ == "$type"@ && expiry.outcome.2@ == "binData"@
        &&& expiry.delay_seconds == 0
    }
}
