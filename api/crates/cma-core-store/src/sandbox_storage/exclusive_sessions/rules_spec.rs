use cma_types::{clock::utc_text_result, content_digest::order::lex_less};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub open spec fn exclusive_epoch_bson_rule(epoch: u64, stored: i64) -> bool {
        (stored as int) == if (epoch as int) <= i64::MAX { epoch as int }
            else { epoch as int - (u64::MAX as int + 1) }
    }

    pub open spec fn exclusive_stamp_millis_rule(millis: i64, clamped: u64) -> bool {
        &&& (clamped == 0) == (millis <= 0)
        &&& millis > 0 ==> (clamped as int) == (millis as int)
    }

    pub open spec fn exclusive_parent_fence_rule(previous: Option<u64>, fence: ParentFence) -> bool {
        match previous {
            None => fence == ParentFence::Advance,
            Some(epoch) => fence matches ParentFence::Keep(stored)
                && exclusive_epoch_bson_rule(epoch, stored),
        }
    }

    pub open spec fn exclusive_parent_result_rule<T, E>(
        observed: Result<Option<T>, E>, result: Result<T, ExclusiveParentError<E>>,
    ) -> bool {
        match result {
            Ok(row) => observed == Ok(Some(row)),
            Err(ExclusiveParentError::Missing) => observed == Ok(None),
            Err(ExclusiveParentError::Driver(error)) => observed == Err(error),
        }
    }

    pub open spec fn exclusive_observed_epoch_rule(stored: Option<i64>, epoch: Option<u64>) -> bool {
        &&& (epoch is Some) == (stored matches Some(value) && value >= 0)
        &&& epoch matches Some(value) ==> stored matches Some(original) && original as int == value as int
    }

    pub open spec fn exclusive_renewal_rule(matched: u64, confirmed: bool) -> bool {
        confirmed == (matched == 1)
    }

    pub open spec fn exclusive_admission_rule(
        session: &str, upsert: Option<Option<&str>>, matched: u64, modified: u64,
        result: ExclusiveAdmission,
    ) -> bool {
        &&& (result is Inserted) == (upsert matches Some(Some(id)) && id@ == session@)
        &&& (result is InspectRetained) == (upsert is None && matched == 1 && modified == 0)
    }

    pub open spec fn exclusive_retained_reclaim_rule(expiry: &str, now: &[u8], result: ExclusiveReclaim) -> bool {
        let invalid = utc_text_result(expiry, None);
        match result {
            ExclusiveReclaim::Unknown => invalid,
            ExclusiveReclaim::Live => !invalid && lex_less(now@, expiry.spec_bytes()),
            ExclusiveReclaim::Expired => !invalid && (
                expiry.spec_bytes() == now@ || lex_less(expiry.spec_bytes(), now@)
            ),
        }
    }

    pub open spec fn exclusive_authority_filter_rule(
        session: &str, sandbox: &str, schema: i64, epoch: u64, runtime: &str, boot: Option<&str>,
        plan: ExclusiveAuthorityFilter,
    ) -> bool {
        &&& plan.session.0@ == "_id"@ && plan.session.1@ == session@
        &&& plan.sandbox.0@ == "sandbox_id"@ && plan.sandbox.1@ == sandbox@
        &&& plan.schema.0@ == "document_schema_version"@ && plan.schema.1 == schema
        &&& plan.epoch.0@ == "epoch"@ && exclusive_epoch_bson_rule(epoch, plan.epoch.1)
        &&& plan.runtime.0@ == "runtime_id"@ && plan.runtime.1@ == runtime@
        &&& plan.boot.0@ == "boot_id"@ && plan.boot.1 == boot
    }

    pub open spec fn exclusive_retained_row_rule(
        expiry: Option<&str>, now: &[u8], result: ExclusiveReclaim,
    ) -> bool {
        match result {
            ExclusiveReclaim::Unknown => !(expiry matches Some(text) && !utc_text_result(text, None)),
            ExclusiveReclaim::Live => expiry matches Some(text) && !utc_text_result(text, None)
                && lex_less(now@, text.spec_bytes()),
            ExclusiveReclaim::Expired => expiry matches Some(text) && !utc_text_result(text, None)
                && (text.spec_bytes() == now@ || lex_less(text.spec_bytes(), now@)),
        }
    }

    /// Only a driver error asks for the refusal. There is then one refusal.
    #[verifier::prophetic]
    pub open spec fn release_refusal_answers<T, E, R, F: FnOnce() -> R>(observed: Result<T, E>, unavailable: F) -> bool {
        observed is Err ==> crate::rules::answers_one_result(unavailable)
    }

    #[verifier::prophetic]
    pub open spec fn exclusive_release_result_rule<T, E, R, F: FnOnce() -> R>(
        observed: Result<T, E>, unavailable: F, result: Result<(), R>,
    ) -> bool {
        match observed {
            Ok(_) => result == Ok(()),
            Err(_) => exists |original: R| #[trigger] unavailable.ensures((), original)
                && result == Err(original),
        }
    }

    pub open spec fn exclusive_parent_write_rule<T>(
        sandbox: &str, runtime: T, schema: i64, previous: Option<u64>, plan: ExclusiveParentWrite<T>,
    ) -> bool {
        &&& plan.parent.0@ == "_id"@ && plan.parent.1@ == sandbox@
        &&& plan.status.0@ == "status"@ && plan.status.1@ == "active"@
        &&& plan.schema.0@ == "document_schema_version"@ && plan.schema.1 == schema
        &&& plan.runtime.0@ == "record.runtime"@ && plan.runtime.1 == runtime
        &&& plan.increment@ == "$inc"@
        &&& plan.activity.0@ == "desktop_activity_fence"@ && plan.activity.1 == 1
        &&& plan.epoch.0@ == "desktop_session_epoch"@ && plan.epoch.1 == 1
        &&& exclusive_parent_fence_rule(previous, plan.fence)
        &&& plan.clock.0@ == "authority_now"@ && plan.clock.1@ == "$$NOW"@
    }

    pub open spec fn exclusive_expiry_clock_rule(issued_at_ms: i64, result: Option<i64>) -> bool {
        let clock = issued_at_ms as int;
        let whole_seconds = if clock >= 0 { clock / 1000 } else { -((-clock) / 1000) };
        let expires = (whole_seconds + 15) * 1000;
        &&& ((result is None) <==> !(i64::MIN as int <= expires <= i64::MAX as int))
        &&& (result matches Some(millis) ==> millis as int == expires)
    }

    /// The clock is read only for a valid epoch. It then has one answer.
    #[verifier::prophetic]
    pub open spec fn claim_clock_answers<F: FnOnce() -> Option<i64>>(retained_epoch: Option<i64>, clock: F) -> bool {
        (retained_epoch matches Some(epoch) && epoch >= 0) ==> crate::rules::answers_one_result(clock)
    }

    #[verifier::prophetic]
    pub open spec fn exclusive_claim_evidence_rule<F: FnOnce() -> Option<i64>>(
        retained_epoch: Option<i64>, clock: F, result: Result<ExclusiveClaimEvidence, ExclusiveClaimEvidenceError>,
    ) -> bool {
        match retained_epoch {
            Some(epoch) if epoch >= 0 => exists |observed: Option<i64>| #[trigger] clock.ensures((), observed)
                && match observed {
                    None => result == Err(ExclusiveClaimEvidenceError::Clock),
                    Some(issued) => match result {
                        Err(ExclusiveClaimEvidenceError::Clock) => exclusive_expiry_clock_rule(issued, None),
                        Err(ExclusiveClaimEvidenceError::Epoch) => false,
                        Ok(facts) => facts.epoch as int == epoch as int && facts.issued_at_ms == issued
                            && exclusive_expiry_clock_rule(issued, Some(facts.expires_at_ms)),
                    },
                },
            _ => result == Err(ExclusiveClaimEvidenceError::Epoch),
        }
    }

    pub open spec fn exclusive_authority_fields_rule(
        sandbox: &str, session: &str, runtime: &str, boot: Option<&str>,
        evidence: ExclusiveClaimEvidence, fields: ExclusiveAuthorityFields,
    ) -> bool {
        &&& fields.sandbox == sandbox
        &&& fields.session == session
        &&& fields.runtime == runtime
        &&& fields.boot == boot
        &&& fields.evidence == evidence
    }

    pub open spec fn exclusive_renewal_write_rule<T>(
        authority: T, previous_expiry: i64, now: &str, issued: i64, expires: i64, expiry_text: &str,
        plan: ExclusiveRenewalWrite<T>,
    ) -> bool {
        &&& plan.authority == authority
        &&& plan.previous_expiry.0@ == "expires_at_ms"@ && plan.previous_expiry.1 == previous_expiry
        &&& plan.live.0@ == "lease_expires_at"@ && plan.live.1@ == "$gt"@ && plan.live.2@ == now@
        &&& plan.set@ == "$set"@
        &&& plan.issued.0@ == "issued_at_ms"@ && plan.issued.1 == issued
        &&& plan.expires.0@ == "expires_at_ms"@ && plan.expires.1 == expires
        &&& plan.expiry_text.0@ == "lease_expires_at"@ && plan.expiry_text.1@ == expiry_text@
    }

    pub open spec fn exclusive_fresh_write_rule(
        sandbox: &str, issued: i64, expires: i64, expiry_text: &str, plan: ExclusiveFreshWrite,
    ) -> bool {
        &&& plan.parent.0@ == "sandbox_id"@ && plan.parent.1@ == sandbox@
        &&& plan.insert_only@ == "$setOnInsert"@
        &&& plan.issued.0@ == "issued_at_ms"@ && plan.issued.1 == issued
        &&& plan.expires.0@ == "expires_at_ms"@ && plan.expires.1 == expires
        &&& plan.expiry_text.0@ == "lease_expires_at"@ && plan.expiry_text.1@ == expiry_text@
    }

    pub open spec fn exclusive_reclaim_query_rule(
        sandbox: &str, now: &str, plan: ExclusiveReclaimQuery,
    ) -> bool {
        &&& plan.parent.0@ == "sandbox_id"@ && plan.parent.1@ == sandbox@
        &&& plan.sort.0@ == "lease_expires_at"@ && plan.sort.1 == -1
        &&& plan.omit_id.0@ == "_id"@ && plan.omit_id.1 == 0
        &&& plan.project_expiry.0@ == "lease_expires_at"@ && plan.project_expiry.1 == 1
        &&& plan.through.0@ == "lease_expires_at"@ && plan.through.1@ == "$lte"@
        &&& plan.through.2@ == now@
    }
}
