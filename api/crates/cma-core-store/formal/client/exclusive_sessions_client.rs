use cma_types::clock::utc_text_result;
use cma_types::content_digest::order::{first_difference, lex_less, symbol};
use vstd::string::StringSliceAdditionalSpecFns;
use cma_core_store::sandbox_storage::exclusive_sessions::rules::*;
use vstd::prelude::*;

verus! {
    pub fn linked_exclusive_epoch_bson(epoch: u64) {
        let stored = exclusive_epoch_bson(epoch);
        let last_positive = exclusive_epoch_bson(9_223_372_036_854_775_807);
        let first_negative = exclusive_epoch_bson(9_223_372_036_854_775_808);
        let maximum = exclusive_epoch_bson(u64::MAX);
        let ghost exact = (epoch <= i64::MAX as u64 ==> stored as int == epoch as int)
            && last_positive == i64::MAX && first_negative == i64::MIN && maximum == -1;
        assert(exact); // checks exclusive_epoch_bson_rule with exclusive_sessions_client::linked_exclusive_epoch_bson in exclusive_sessions::exclusive_authority_uses_the_legacy_signed_epoch
    }

    pub fn linked_exclusive_stamp_millis(millis: i64) {
        let stamp = exclusive_stamp_millis(millis);
        let retained = exclusive_stamp_millis(15_009);
        let clamped = exclusive_stamp_millis(-9);
        assert((millis > 0 ==> stamp as int == millis as int) && retained == 15_009 && clamped == 0); // checks exclusive_stamp_millis_rule with exclusive_sessions_client::linked_exclusive_stamp_millis in exclusive_sessions::desktop_time_projection_keeps_the_original_epoch_floor
    }

    pub fn linked_exclusive_parent_fence(previous: u64) {
        let initial = exclusive_parent_fence(None);
        let renewed = exclusive_parent_fence(Some(previous));
        let one = exclusive_parent_fence(Some(1));
        let ghost expected = renewed matches ParentFence::Keep(stored)
            && if previous as int <= i64::MAX { stored as int == previous as int } else { stored < 0 };
        assert(initial == ParentFence::Advance && expected && one == ParentFence::Keep(1)); // checks exclusive_parent_fence_rule with exclusive_sessions_client::linked_exclusive_parent_fence in exclusive_sessions::exclusive_parent_fence_preserves_the_previous_epoch
    }

    pub fn linked_exclusive_parent_result(observed: Result<Option<u64>, u32>) {
        let result = exclusive_parent_result(observed);
        let present = exclusive_parent_result(Ok::<_, u32>(Some(17u64)));
        let missing = exclusive_parent_result(Ok::<Option<u64>, u32>(None));
        let failed = exclusive_parent_result(Err::<Option<u64>, _>(31u32));
        let ghost exact = match observed {
            Ok(Some(row)) => result == Ok(row),
            Ok(None) => result == Err(ExclusiveParentError::Missing),
            Err(error) => result == Err(ExclusiveParentError::Driver(error)),
        };
        let ghost concrete = present == Ok(17) && missing == Err(ExclusiveParentError::Missing)
            && failed == Err(ExclusiveParentError::Driver(31));
        assert(exact && concrete); // checks exclusive_parent_result_rule with exclusive_sessions_client::linked_exclusive_parent_result in exclusive_sessions::only_the_updated_parent_supplies_epoch_and_clock
    }

    pub fn linked_exclusive_observed_epoch(value: i64) {
        let decoded = exclusive_observed_epoch(Some(value));
        let zero = exclusive_observed_epoch(Some(0));
        let missing = exclusive_observed_epoch(None);
        let ghost expected = (decoded is Some) == (value >= 0)
            && (decoded matches Some(epoch) ==> epoch as int == value as int);
        assert(expected && zero == Some(0u64) && missing is None); // checks exclusive_observed_epoch_rule with exclusive_sessions_client::linked_exclusive_observed_epoch in exclusive_sessions::exclusive_observed_epoch_requires_a_nonnegative_signed_value
    }

    pub fn linked_exclusive_renewal(matched: u64) {
        let observed = exclusive_renewal(matched);
        let one = exclusive_renewal(1);
        let none = exclusive_renewal(0);
        assert(observed == (matched == 1) && one && !none); // checks exclusive_renewal_rule with exclusive_sessions_client::linked_exclusive_renewal in exclusive_sessions::exclusive_renewal_needs_exactly_one_lease
    }

    pub fn linked_exclusive_admission(session: &str, observed: &str, matched: u64, modified: u64) {
        let applied = exclusive_admission(session, Some(Some(observed)), matched, modified);
        let retained = exclusive_admission(session, None, matched, modified);
        let inserted = exclusive_admission("desktop-a", Some(Some("desktop-a")), 0, 0);
        let foreign = exclusive_admission("desktop-a", Some(Some("desktop-b")), 1, 0);
        let invalid = exclusive_admission("desktop-a", Some(None), 1, 0);
        let ghost exact = (applied is Inserted) == (session@ == observed@)
            && (retained is InspectRetained) == (matched == 1 && modified == 0)
            && (inserted is Inserted) && (foreign is Unavailable) && (invalid is Unavailable);
        assert(exact); // checks exclusive_admission_rule with exclusive_sessions_client::linked_exclusive_admission in exclusive_sessions::exclusive_upsert_must_confirm_the_original_session
    }

    proof fn leading_byte_orders(before: Seq<u8>, after: Seq<u8>)
        requires before.len() > 0, after.len() > 0, before[0] < after[0],
        ensures lex_less(before, after), !lex_less(after, before),
    {
        assert(first_difference(before, after, 0));
        if lex_less(after, before) {
            let i = choose |i: int| #[trigger] first_difference(after, before, i);
            if i > 0 {
                assert(symbol(after, 0) == symbol(before, 0));
            }
        }
    }

    pub fn linked_exclusive_retained_reclaim(valid: &str)
        requires valid.spec_bytes() == seq![
            49u8, 57, 55, 48, 45, 48, 49, 45, 48, 49, 84, 48, 48, 58, 48, 48, 58, 48, 48, 90,
        ],
    {
        let early: &[u8] = &[b'0'];
        let late: &[u8] = &[b'Z'];
        proof {
            reveal_strlit("");
            assert(!utc_text_result(valid, None)) by {
                assert(cma_types::clock::checked::timestamp(seq![
                    49u8, 57, 55, 48, 45, 48, 49, 45, 48, 49, 84, 48, 48, 58, 48, 48, 58, 48, 48, 90,
                ], Some(0u64))) by (compute);
            }
            assert(utc_text_result("", None)) by {
                assert(vstd::utf8::encode_utf8(seq![]) == seq![]) by (compute);
                assert(""@ =~= seq![]);
            }
            leading_byte_orders(early@, valid.spec_bytes());
            leading_byte_orders(valid.spec_bytes(), late@);
        }
        let rejected = exclusive_retained_reclaim("", early);
        let live = exclusive_retained_reclaim(valid, early);
        let expired = exclusive_retained_reclaim(valid, late);
        assert(rejected is Unknown && live is Live && expired is Expired); // checks exclusive_retained_reclaim_rule with exclusive_sessions_client::linked_exclusive_retained_reclaim in exclusive_sessions::exclusive_reclaim_requires_valid_nonfuture_retained_text
    }

    pub fn linked_exclusive_authority_filter(session: &str, sandbox: &str, runtime: &str, boot: Option<&str>) {
        let plan = exclusive_authority_filter(session, sandbox, 1, 27, runtime, boot);
        let null = exclusive_authority_filter("desktop", "sandbox", 1, u64::MAX, "runtime", None);
        let ghost exact =
            plan.session.0@ == "_id"@ && plan.session.1@ == session@
            && plan.sandbox.0@ == "sandbox_id"@ && plan.sandbox.1@ == sandbox@
            && plan.schema.0@ == "document_schema_version"@ && plan.schema.1 == 1
            && plan.epoch.0@ == "epoch"@ && plan.epoch.1 == 27
            && plan.runtime.0@ == "runtime_id"@ && plan.runtime.1@ == runtime@
            && plan.boot.0@ == "boot_id"@ && plan.boot.1 == boot
            && null.session.1@ == "desktop"@ && null.sandbox.1@ == "sandbox"@
            && null.epoch.1 == -1 && null.boot.1 is None;
        assert(exact); // checks exclusive_authority_filter_rule with exclusive_sessions_client::linked_exclusive_authority_filter in exclusive_sessions::the_live_release_filter_binds_every_authority_field
    }

    pub fn linked_exclusive_retained_row(expiry: Option<&str>, now: &[u8]) {
        let result = exclusive_retained_row(expiry, now);
        let absent = exclusive_retained_row(None, &[b'0']);
        let invalid = exclusive_retained_row(Some(""), &[b'0']);
        proof {
            reveal_strlit("");
            assert(utc_text_result("", None)) by {
                assert(vstd::utf8::encode_utf8(seq![]) == seq![]) by (compute);
                assert(""@ =~= seq![]);
            }
        }
        let ghost valid = expiry matches Some(text) && !utc_text_result(text, None);
        let ghost exact = (result is Unknown) == !valid
            && ((result is Live) == (expiry matches Some(text) && valid && lex_less(now@, text.spec_bytes())))
            && ((result is Expired) == (expiry matches Some(text) && valid
                && (text.spec_bytes() == now@ || lex_less(text.spec_bytes(), now@))));
        assert(exact && absent is Unknown && invalid is Unknown); // checks exclusive_retained_row_rule with exclusive_sessions_client::linked_exclusive_retained_row in exclusive_sessions::missing_or_malformed_retained_expiry_is_unavailable
    }

    pub fn linked_exclusive_release_result(observed: Result<u64, u32>) {
        let actual = exclusive_release_result(observed,
            || -> (output: u32) ensures output == 19, { 19 });
        let duplicate = exclusive_release_result(Ok::<_, u32>(0u64),
            || -> (output: u32) requires false, ensures output == 19, { 19 });
        let failed = exclusive_release_result(Err::<u64, _>(3u32),
            || -> (output: u32) ensures output == 19, { 19 });
        assert((actual is Ok <==> observed is Ok) && duplicate == Ok(()) && failed == Err(19)); // checks exclusive_release_result_rule with exclusive_sessions_client::linked_exclusive_release_result in exclusive_sessions::release_ignores_delete_count_and_routes_driver_failures
    }

    pub fn linked_exclusive_parent_write(sandbox: &str, runtime: u32) {
        let claim = exclusive_parent_write(sandbox, runtime, 1, None);
        let renew = exclusive_parent_write("sandbox", 17u32, 1, Some(19));
        let ghost exact =
            claim.parent.0@ == "_id"@ && claim.parent.1@ == sandbox@
            && claim.status.0@ == "status"@ && claim.status.1@ == "active"@
            && claim.schema.0@ == "document_schema_version"@ && claim.schema.1 == 1
            && claim.runtime.0@ == "record.runtime"@ && claim.runtime.1 == runtime
            && claim.increment@ == "$inc"@
            && claim.activity.0@ == "desktop_activity_fence"@ && claim.activity.1 == 1
            && claim.epoch.0@ == "desktop_session_epoch"@ && claim.epoch.1 == 1
            && claim.fence is Advance
            && claim.clock.0@ == "authority_now"@ && claim.clock.1@ == "$$NOW"@
            && renew.parent.1@ == "sandbox"@ && renew.runtime.1 == 17
            && renew.fence == ParentFence::Keep(19);
        assert(exact); // checks exclusive_parent_write_rule with exclusive_sessions_client::linked_exclusive_parent_write in exclusive_sessions::claim_and_renewal_write_the_exact_active_runtime_parent
    }

    pub fn linked_exclusive_expiry_clock(issued: i64) {
        let actual = exclusive_expiry_clock(issued);
        let below = exclusive_expiry_clock(9_223_372_036_854_760_999);
        let beyond = exclusive_expiry_clock(9_223_372_036_854_761_000);
        let negative = exclusive_expiry_clock(-1);
        let ghost exact =
            (actual matches Some(millis) ==> millis % 1000 == 0)
            && below == Some(9_223_372_036_854_775_000)
            && beyond is None && negative == Some(15_000);
        assert(exact); // checks exclusive_expiry_clock_rule with exclusive_sessions_client::linked_exclusive_expiry_clock in exclusive_sessions::desktop_expiry_refuses_the_first_unrepresentable_millisecond
    }

    pub fn linked_exclusive_claim_evidence(epoch: i64) {
        let exact = exclusive_claim_evidence(Some(epoch),
            || -> (now: Option<i64>) ensures now == Some(15_999i64), { Some(15_999) });
        let no_epoch = exclusive_claim_evidence(None,
            || -> (now: Option<i64>) requires false, ensures now == None, { None });
        let no_clock = exclusive_claim_evidence(Some(19),
            || -> (now: Option<i64>) ensures now == None, { None });
        let outside = exclusive_claim_evidence(Some(19),
            || -> (now: Option<i64>) ensures now == Some(9_223_372_036_854_761_000i64),
            { Some(9_223_372_036_854_761_000) });
        let ghost correct =
            (epoch < 0 ==> exact == Err(ExclusiveClaimEvidenceError::Epoch))
            && (epoch >= 0 ==> ((&exact) matches Ok(facts) && facts.epoch as int == epoch as int
                && facts.issued_at_ms == 15_999 && facts.expires_at_ms == 30_000))
            && no_epoch == Err(ExclusiveClaimEvidenceError::Epoch)
            && no_clock == Err(ExclusiveClaimEvidenceError::Clock)
            && outside == Err(ExclusiveClaimEvidenceError::Clock);
        assert(correct); // checks exclusive_claim_evidence_rule with exclusive_sessions_client::linked_exclusive_claim_evidence in exclusive_sessions::desktop_claim_rejects_the_epoch_before_observing_the_clock
    }

    pub fn linked_exclusive_authority_fields(
        sandbox: &str, session: &str, runtime: &str, boot: Option<&str>,
        epoch: u64, issued: i64, expires: i64,
    ) {
        let fields = exclusive_authority_fields(sandbox, session, runtime, boot, ExclusiveClaimEvidence {
            epoch, issued_at_ms: issued, expires_at_ms: expires,
        });
        let literal = exclusive_authority_fields("sandbox", "session", "runtime", None, ExclusiveClaimEvidence {
            epoch: 7, issued_at_ms: 80_019, expires_at_ms: 95_000,
        });
        let ghost exact = fields.sandbox@ == sandbox@ && fields.session@ == session@
            && fields.runtime@ == runtime@ && fields.boot == boot
            && fields.evidence.epoch == epoch && fields.evidence.issued_at_ms == issued
            && fields.evidence.expires_at_ms == expires
            && literal.sandbox@ == "sandbox"@ && literal.session@ == "session"@
            && literal.runtime@ == "runtime"@ && literal.boot is None
            && literal.evidence.epoch == 7 && literal.evidence.issued_at_ms == 80_019
            && literal.evidence.expires_at_ms == 95_000;
        assert(exact); // checks exclusive_authority_fields_rule with exclusive_sessions_client::linked_exclusive_authority_fields in exclusive_sessions::desktop_authority_preserves_request_fields_and_parent_evidence
    }

    pub fn linked_exclusive_renewal_write(previous: u32, previous_expiry: i64, now: &str) {
        let plan = exclusive_renewal_write(previous, previous_expiry, now, 90_017, 105_000, "new");
        let ghost exact =
            plan.authority == previous
            && plan.previous_expiry.0@ == "expires_at_ms"@ && plan.previous_expiry.1 == previous_expiry
            && plan.live.0@ == "lease_expires_at"@ && plan.live.1@ == "$gt"@ && plan.live.2@ == now@
            && plan.set@ == "$set"@
            && plan.issued.0@ == "issued_at_ms"@ && plan.issued.1 == 90_017
            && plan.expires.0@ == "expires_at_ms"@ && plan.expires.1 == 105_000
            && plan.expiry_text.0@ == "lease_expires_at"@ && plan.expiry_text.1@ == "new"@;
        assert(exact); // checks exclusive_renewal_write_rule with exclusive_sessions_client::linked_exclusive_renewal_write in exclusive_sessions::renewal_filters_by_original_expiry_and_writes_the_new_clock
    }

    pub fn linked_exclusive_reclaim_query(sandbox: &str, now: &str) {
        let plan = exclusive_reclaim_query(sandbox, now);
        let literal = exclusive_reclaim_query("retained", "cutoff");
        let ghost exact =
            plan.parent.0@ == "sandbox_id"@ && plan.parent.1@ == sandbox@
            && plan.sort.0@ == "lease_expires_at"@ && plan.sort.1 == -1
            && plan.omit_id.0@ == "_id"@ && plan.omit_id.1 == 0
            && plan.project_expiry.0@ == "lease_expires_at"@ && plan.project_expiry.1 == 1
            && plan.through.0@ == "lease_expires_at"@ && plan.through.1@ == "$lte"@
            && plan.through.2@ == now@
            && literal.parent.1@ == "retained"@ && literal.through.2@ == "cutoff"@;
        assert(exact); // checks exclusive_reclaim_query_rule with exclusive_sessions_client::linked_exclusive_reclaim_query in exclusive_sessions::reclaim_reads_the_latest_lease_and_deletes_only_through_the_cutoff
    }

    pub fn linked_exclusive_fresh_write(sandbox: &str, issued: i64, expires: i64, expiry: &str) {
        let plan = exclusive_fresh_write(sandbox, issued, expires, expiry);
        let literal = exclusive_fresh_write("fresh-sandbox", 90_017, 105_000, "next");
        let ghost exact =
            plan.parent.0@ == "sandbox_id"@ && plan.parent.1@ == sandbox@
            && plan.insert_only@ == "$setOnInsert"@
            && plan.issued.0@ == "issued_at_ms"@ && plan.issued.1 == issued
            && plan.expires.0@ == "expires_at_ms"@ && plan.expires.1 == expires
            && plan.expiry_text.0@ == "lease_expires_at"@ && plan.expiry_text.1@ == expiry@
            && literal.parent.1@ == "fresh-sandbox"@ && literal.issued.1 == 90_017
            && literal.expires.1 == 105_000 && literal.expiry_text.1@ == "next"@;
        assert(exact); // checks exclusive_fresh_write_rule with exclusive_sessions_client::linked_exclusive_fresh_write in exclusive_sessions::fresh_claim_inserts_the_same_exact_authority_used_after_reclaim
    }

    /// The same delete has one result.
    proof fn a_release_has_one_result<T, E, R, F: FnOnce() -> R>(
        observed: Result<T, E>, unavailable: F, one: Result<(), R>, other: Result<(), R>,
    )
        requires
            release_refusal_answers(observed, unavailable),
            exclusive_release_result_rule(observed, unavailable, one),
            exclusive_release_result_rule(observed, unavailable, other),
        ensures
            one == other,
    {
    }

    /// The same epoch and clock have one result.
    proof fn a_claim_has_one_evidence<F: FnOnce() -> Option<i64>>(
        retained_epoch: Option<i64>, clock: F, one: Result<ExclusiveClaimEvidence, ExclusiveClaimEvidenceError>, other: Result<ExclusiveClaimEvidence, ExclusiveClaimEvidenceError>,
    )
        requires
            claim_clock_answers(retained_epoch, clock),
            exclusive_claim_evidence_rule(retained_epoch, clock, one),
            exclusive_claim_evidence_rule(retained_epoch, clock, other),
        ensures
            one == other,
    {
    }
}
