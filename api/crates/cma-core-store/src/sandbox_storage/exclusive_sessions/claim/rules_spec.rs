use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub open spec fn exclusive_claim_text(text: Seq<char>) -> bool {
        exists|i: int| 0 <= i < text.len() && !(#[trigger] text[i]).is_whitespace()
    }

    pub open spec fn exclusive_claim_target(requested: ClaimIdentity<'_>) -> bool {
        &&& exclusive_claim_text(requested.sandbox@)
        &&& exclusive_claim_text(requested.session@)
        &&& requested.session.spec_bytes().len() <= 128
    }

    pub open spec fn exclusive_claim_same(left: ClaimIdentity<'_>, right: ClaimIdentity<'_>) -> bool {
        &&& left.sandbox@ == right.sandbox@
        &&& left.session@ == right.session@
        &&& left.runtime@ == right.runtime@
        &&& match (left.boot, right.boot) {
            (Some(left), Some(right)) => left@ == right@,
            (None, None) => true,
            _ => false,
        }
    }

    pub open spec fn exclusive_claim_request_rule<R>(
        requested: ClaimIdentity<'_>, previous: Option<PreviousClaim<'_>>, invalid: R, conflict: R,
        result: Result<(), R>,
    ) -> bool {
        if !exclusive_claim_target(requested) {
            result == Err(invalid)
        } else if previous matches Some(lease) && !(lease.valid && exclusive_claim_same(lease.identity, requested)) {
            result == Err(conflict)
        } else {
            result == Ok(())
        }
    }

    pub open spec fn exclusive_claim_step_rule<T, R, E>(
        end: ClaimEnd<T, R, E>, unavailable: R, step: ClaimStep<T, R>,
    ) -> bool {
        match step {
            ClaimStep::Finished(Ok(lease)) => end == ClaimEnd::<T, R, E>::Sent(lease, CommitResolution::Committed),
            ClaimStep::Again => (end matches ClaimEnd::Sent(_, resolution) && resolution is Retry)
                || end == (ClaimEnd::<T, R, E>::Driver { transient: true }),
            ClaimStep::Finished(Err(refusal)) => match end {
                ClaimEnd::Refused(original) => refusal == original,
                ClaimEnd::Sent(_, resolution) => refusal == unavailable && (resolution is Unknown || resolution is Failed),
                ClaimEnd::Driver { transient } => refusal == unavailable && !transient,
            },
        }
    }

    pub open spec fn exclusive_claim_pause_rule(attempt: usize, pause: Option<u64>) -> bool {
        match pause {
            Some(millis) => attempt < 8
                && millis == 1u64 << (if attempt < 5 { attempt as u64 } else { 5u64 }),
            None => attempt >= 8,
        }
    }
}
