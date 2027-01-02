use cma_core_store::creation_evidence::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_creation_sandbox_id(accepted: &str, empty_suffix: &str)
    requires
        accepted.spec_bytes() == seq![115u8, 98u8, 120u8, 95u8, 97u8],
        empty_suffix.spec_bytes() == seq![115u8, 98u8, 120u8, 95u8],
{
    let valid = valid_sandbox_id(accepted);
    let empty = valid_sandbox_id(empty_suffix);
    assert(valid && !empty); // checks creation_sandbox_id with creation_evidence_client::check_creation_sandbox_id in strand_c::creation_evidence_requires_exact_id_and_linkage
}

pub fn check_creation_publishable(accepted: &str)
    requires accepted.spec_bytes() == seq![115u8, 98u8, 120u8, 95u8, 97u8],
{
    let direct = permits_created(accepted, true, false);
    let linked = permits_created(accepted, false, true);
    let absent = permits_created(accepted, false, false);
    assert(direct && linked && !absent); // checks creation_publishable with creation_evidence_client::check_creation_publishable in strand_c::creation_evidence_requires_exact_id_and_linkage
}

pub fn check_linked_pending() {
    proof! {
        reveal_strlit("ready");
        reveal_strlit("failed");
        reveal_strlit("settled");
        reveal_strlit("queued");
        reveal_strlit("running");
        reveal_strlit("waiting_for_connection");
    }
    let ready = linked_pending("ready");
    let failed = linked_pending("failed");
    let settled = linked_pending("settled");
    assert(ready is InProgress && failed is RecoveryRequired && settled is InvalidOperationStatus); // checks creation_linked_pending with creation_evidence_client::check_linked_pending in strand_c::pending_evidence_uses_the_stored_status_or_live_lease
}

pub fn check_unlinked_pending(expiry: i64, now: i64) {
    let pending = unlinked_pending(expiry, now);
    let exact = unlinked_pending(12, 12);
    let one_left = unlinked_pending(12, 11);
    assert((pending == (now < expiry)) && !exact && one_left); // checks creation_unlinked_pending with creation_evidence_client::check_unlinked_pending in strand_c::pending_evidence_uses_the_stored_status_or_live_lease
}

pub fn check_creation_lookup_matches_record(requested: &str, stored: &str) {
    let observed = lookup_matches_record(None, Some(requested), Some(stored));
    let omitted = lookup_matches_record(None, None, None);
    let exact = lookup_matches_record(None, Some("operation-a"), Some("operation-a"));
    let wrong = lookup_matches_record(None, Some("operation-a"), Some("operation-b"));
    let missing = lookup_matches_record(None, Some("operation-a"), None);
    let claimed = lookup_matches_record(Some(""), Some("operation-a"), Some("operation-a"));
    proof {
        reveal_strlit("operation-a");
        reveal_strlit("operation-b");
    }
    assert((observed == (requested@ == stored@)) && omitted && exact && !wrong && !missing && !claimed); // checks creation_lookup_matches_record with creation_evidence_client::check_creation_lookup_matches_record in strand_c::durable_creation_lookup_requires_its_exact_operation
}

pub fn check_creation_requested_identifier_matches(requested: &str, stored: &str) {
    let unrestricted = requested_identifier_matches(None, Some(stored));
    let missing = requested_identifier_matches(Some(requested), None);
    let actual = requested_identifier_matches(Some(requested), Some(stored));
    let exact = requested_identifier_matches(Some("generation"), Some("generation"));
    let prefix = requested_identifier_matches(Some("gen"), Some("generation"));
    proof {
        reveal_strlit("gen");
        reveal_strlit("generation");
    }
    assert(unrestricted && !missing && (actual == (requested@ == stored@)) && exact && !prefix); // checks creation_requested_identifier_matches with creation_evidence_client::check_creation_requested_identifier_matches in strand_c::retained_creation_identifiers_match_exactly_when_supplied
}

pub fn check_creation_lookup_allows_coverage(claim: Option<&str>, operation: Option<&str>) {
    let actual = lookup_allows_coverage(claim, operation);
    let unscoped = lookup_allows_coverage(None, None);
    let claimed = lookup_allows_coverage(Some(""), None);
    let linked = lookup_allows_coverage(None, Some("operation-a"));
    assert((actual ==> claim is None && operation is None) && unscoped && !claimed && !linked); // checks creation_lookup_allows_coverage with creation_evidence_client::check_creation_lookup_allows_coverage in strand_c::missing_creation_evidence_uses_unscoped_coverage_only
}

pub fn check_creation_legacy_origin(
    sandbox_id: &str, owner: &str, operation: &str, observed_operation: &str, saved: &str,
)
    requires sandbox_id.spec_bytes() == seq![115u8, 98u8, 120u8, 95u8, 97u8],
{
    let exact = legacy_creation_sandbox(owner, operation,
        RetainedCreationOrigin { sandbox_id, owner, kind: "lifecycle", operation }, Some(sandbox_id));
    let observed = legacy_creation_sandbox(owner, operation,
        RetainedCreationOrigin { sandbox_id, owner, kind: "lifecycle", operation: observed_operation }, None);
    let foreign = legacy_creation_sandbox("owner-a", operation,
        RetainedCreationOrigin { sandbox_id, owner: "owner-b", kind: "lifecycle", operation }, None);
    let wrong_kind = legacy_creation_sandbox(owner, operation,
        RetainedCreationOrigin { sandbox_id, owner, kind: "trigger", operation }, None);
    let saved_result = legacy_creation_sandbox(owner, operation,
        RetainedCreationOrigin { sandbox_id, owner, kind: "lifecycle", operation }, Some(saved));
    proof {
        reveal_strlit("lifecycle");
        reveal_strlit("trigger");
        reveal_strlit("owner-a");
        reveal_strlit("owner-b");
    }
    let ghost agrees = exact == Some(sandbox_id) && foreign is None && wrong_kind is None
        && observed == (if observed_operation@ == operation@ { Some(sandbox_id) } else { None })
        && saved_result == (if saved@ == sandbox_id@ { Some(sandbox_id) } else { None });
    assert(agrees); // checks creation_legacy_origin with creation_evidence_client::check_creation_legacy_origin in strand_c::retained_creation_requires_the_exact_sandbox_origin
}

pub fn check_creation_owner_day_coverage(day: i64, seconds: u64) {
    proof {
        reveal_strlit("completed");
        reveal_strlit("requested");
    }
    let observe_seconds = || -> (output: Option<u64>)
        ensures output == Some(seconds), { Some(seconds) };
    let boundary_seconds = || -> (output: Option<u64>)
        ensures output == Some(172_799), { Some(172_799) };
    let absent_seconds = || -> (output: Option<u64>)
        ensures output is None, { None };
    assert(observe_seconds.ensures((), Some(seconds)));
    assert(boundary_seconds.ensures((), Some(172_799u64)));
    assert(absent_seconds.ensures((), None::<u64>));
    let observed = retained_owner_day_coverage(day, Some("completed"), observe_seconds);
    let equal_day = retained_owner_day_coverage(1, Some("completed"), boundary_seconds);
    let next_day = retained_owner_day_coverage(2, Some("completed"), boundary_seconds);
    let missing_time = retained_owner_day_coverage(2, Some("completed"), absent_seconds);
    let pending = retained_owner_day_coverage(2, Some("requested"),
        || -> Option<u64> requires false, { None });
    let missing_status = retained_owner_day_coverage(2, None,
        || -> Option<u64> requires false, { None });
    let ghost exact = observed == Some(day as int > seconds as int / 86_400)
        && equal_day == Some(false) && next_day == Some(true) && missing_time is None
        && pending == Some(false) && missing_status is None;
    assert(exact); // checks creation_owner_day_coverage with creation_evidence_client::check_creation_owner_day_coverage in strand_c::creation_day_coverage_refuses_the_erasure_day
}

pub fn check_creation_legacy_receipt(raw: &[u8], at_limit: &[u8], over_limit: &[u8])
    requires at_limit@.len() == 65_536, over_limit@.len() == 65_537,
{
    let result = legacy_receipt_bytes(RetainedReceipt::Generic(raw));
    let absent = legacy_receipt_bytes(RetainedReceipt::Absent);
    let invalid = legacy_receipt_bytes(RetainedReceipt::Invalid);
    let within = legacy_receipt_bytes(RetainedReceipt::Generic(at_limit));
    let outside = legacy_receipt_bytes(RetainedReceipt::Generic(over_limit));
    let ghost exact = result == (if raw@.len() <= 65_536 { Some(Some(raw)) } else { None })
        && absent == Some(None) && invalid is None && within == Some(Some(at_limit)) && outside is None;
    assert(exact); // checks creation_legacy_receipt with creation_evidence_client::check_creation_legacy_receipt in strand_c::retained_creation_receipt_caps_the_original_bytes
}

pub fn check_creation_legacy_claim_visible(expired: Option<bool>, retained: Option<bool>) {
    proof {
        reveal_strlit("null");
        reveal_strlit("missing");
        reveal_strlit("binData");
        reveal_strlit("string");
    }
    let expired_without_fields = legacy_claim_visible(Some(true), None, None);
    let missing_clock = legacy_claim_visible(None, Some("missing"), None);
    let no_payload = legacy_claim_visible(Some(false), Some("null"), None);
    let unsupported = legacy_claim_visible(Some(false), Some("string"), Some(true));
    let binary = legacy_claim_visible(expired, Some("binData"), retained);
    let ghost exact = expired_without_fields == Some(false) && missing_clock is None
        && no_payload == Some(true) && unsupported is None
        && binary == match expired {
            Some(true) => Some(false),
            Some(false) if retained == Some(true) => Some(true),
            _ => None,
        };
    assert(exact); // checks creation_legacy_claim_visible with creation_evidence_client::check_creation_legacy_claim_visible in strand_c::creation_claim_read_respects_expiry_and_binary_retention
}

pub fn check_creation_has_no_existing_target(sandbox: bool, workspace: bool) {
    let both_absent = has_no_existing_target(false, false);
    let sandbox_only = has_no_existing_target(true, false);
    let workspace_only = has_no_existing_target(false, true);
    let actual = has_no_existing_target(sandbox, workspace);
    assert(both_absent && !sandbox_only && !workspace_only && actual == (!sandbox && !workspace)); // checks creation_has_no_existing_target with creation_evidence_client::check_creation_has_no_existing_target in strand_c::retained_creation_requires_absent_targets
}

pub fn check_creation_legacy_absence(status: &str) {
    proof {
        reveal_strlit("queued");
        reveal_strlit("running");
        reveal_strlit("ready");
        reveal_strlit("waiting_for_connection");
        reveal_strlit("failed");
    }
    let saved = legacy_origin_absence(Some("sbx_a"),
        || -> Option<&str> requires false, { None });
    let ready_status = || -> (output: Option<&str>)
        ensures output == Some("ready"), { Some("ready") };
    let failed_status = || -> (output: Option<&str>)
        ensures output == Some("failed"), { Some("failed") };
    let absent_status = || -> (output: Option<&str>)
        ensures output is None, { None };
    let observed_status = || -> (output: Option<&str>)
        ensures output == Some(status), { Some(status) };
    assert(ready_status.ensures((), Some("ready")));
    assert(failed_status.ensures((), Some("failed")));
    assert(absent_status.ensures((), None::<&str>));
    assert(observed_status.ensures((), Some(status)));
    let ready = legacy_origin_absence(None, ready_status);
    let failed = legacy_origin_absence(None, failed_status);
    let unreadable = legacy_origin_absence(None, absent_status);
    let actual = legacy_origin_absence(None, observed_status);
    let ghost live = status@ == "queued"@ || status@ == "running"@ || status@ == "ready"@
        || status@ == "waiting_for_connection"@;
    let ghost exact = saved == Some(false) && ready == Some(true) && failed == Some(false)
        && unreadable is None && actual == Some(live);
    assert(exact); // checks creation_legacy_absence with creation_evidence_client::check_creation_legacy_absence in strand_c::retained_creation_absence_preserves_live_or_recovery
}

pub fn check_creation_legacy_wire<'a>(deployment: &'a str, digest: &'a str, observed_digest: &'a str) {
    proof {
        reveal_strlit("deployment-a");
        reveal_strlit("deployment-b");
    }
    let read_fields = |input: (Option<&'a str>, Option<&'a str>)| -> (out: (Option<&'a str>, Option<&'a str>))
        ensures out == input, { input };
    let observed = (Some(deployment), Some(observed_digest));
    let matching = (Some(deployment), Some(digest));
    let foreign = (Some("deployment-b"), None);
    let missing_digest = (Some(deployment), None);
    assert(read_fields.ensures((observed,), observed));
    assert(read_fields.ensures((matching,), matching));
    assert(read_fields.ensures((foreign,), foreign));
    assert(read_fields.ensures((missing_digest,), missing_digest));
    let actual = legacy_wire_evidence(LegacyWireEnvelope::Present(observed),
        true, deployment, digest, read_fields);
    let exact = legacy_wire_evidence(LegacyWireEnvelope::Present(matching),
        true, deployment, digest, read_fields);
    let wrong_deployment = legacy_wire_evidence(LegacyWireEnvelope::Present(foreign),
        true, "deployment-a", digest, read_fields);
    let unreadable = legacy_wire_evidence(LegacyWireEnvelope::Present(missing_digest),
        true, deployment, digest, read_fields);
    let malformed = legacy_wire_evidence(LegacyWireEnvelope::<()>::Malformed, false, deployment, digest,
        |_: ()| -> (Option<&str>, Option<&str>) requires false, { (None, None) });
    let unsupported = legacy_wire_evidence(LegacyWireEnvelope::Present(()), false, deployment, digest,
        |_: ()| -> (Option<&str>, Option<&str>) requires false, { (None, None) });
    let ghost agrees = exact is Exact && wrong_deployment is Conflict && unreadable is Malformed
        && malformed is Malformed && unsupported is Unavailable
        && ((actual is Exact) <==> (observed_digest@ == digest@))
        && ((actual is Conflict) <==> (observed_digest@ != digest@));
    assert(agrees); // checks creation_legacy_wire with creation_evidence_client::check_creation_legacy_wire in strand_c::retained_creation_wire_preserves_refusal_precedence
}

pub fn check_creation_legacy_claim_lookup(owner: &str, key: &str) {
    let plan = legacy_claim_lookup(owner, key);
    let ghost exact = plan.compound_id@ == "_id"@
        && plan.subject.0@ == "subject"@ && plan.subject.1@ == owner@
        && plan.operation.0@ == "operation"@ && plan.operation.1@ == "sandbox:create"@
        && plan.key.0@ == "key"@ && plan.key.1@ == key@;
    assert(exact); // checks creation_legacy_claim_lookup with creation_evidence_client::check_creation_legacy_claim_lookup in strand_c::retained_creation_lookup_keeps_exact_subject_and_request_key
}

pub fn check_creation_legacy_bootstrap_lookup(owner: &str, key: &str) {
    let plan = legacy_bootstrap_lookup(owner, key);
    let ghost exact = plan.owner.0@ == "owner"@ && plan.owner.1@ == owner@
        && plan.key.0@ == "key"@ && plan.key.1@ == key@;
    assert(exact); // checks creation_legacy_bootstrap_lookup with creation_evidence_client::check_creation_legacy_bootstrap_lookup in strand_c::retained_creation_lookup_keeps_exact_subject_and_request_key
}

pub fn check_creation_legacy_origin_lookup(owner: &str, operation: &str) {
    let plan = legacy_origin_lookup(owner, operation);
    let ghost exact = plan.owner.0@ == "owner"@ && plan.owner.1@ == owner@
        && plan.kind.0@ == "origin_type"@ && plan.kind.1@ == "lifecycle"@
        && plan.operation.0@ == "origin_operation_id"@ && plan.operation.1@ == operation@
        && plan.projection@[0]@ == "_id"@ && plan.projection@[1]@ == "document_schema_version"@
        && plan.projection@[2]@ == "record.owner"@ && plan.projection@[3]@ == "record.origin"@
        && plan.include == 1;
    assert(exact); // checks creation_legacy_origin_lookup with creation_evidence_client::check_creation_legacy_origin_lookup in strand_c::retained_creation_origin_lookup_uses_exact_owner_and_operation
}

proof fn retained_owner_day_coverage_has_unique_result<F: FnOnce() -> Option<u64>>(
    day: i64,
    status: Option<&str>,
    request_seconds: F,
    one: Option<bool>,
    other: Option<bool>,
)
    requires
        retained_owner_day_coverage_one_answer(status, request_seconds),
        creation_owner_day_coverage(day, status, request_seconds, one),
        creation_owner_day_coverage(day, status, request_seconds, other),
    ensures
        one == other,
{
}

proof fn legacy_origin_absence_has_unique_result<'a, F: FnOnce() -> Option<&'a str>>(
    saved_sandbox: Option<&str>,
    status: F,
    one: Option<bool>,
    other: Option<bool>,
)
    requires
        legacy_origin_absence_one_answer(saved_sandbox, status),
        creation_legacy_absence(saved_sandbox, status, one),
        creation_legacy_absence(saved_sandbox, status, other),
    ensures
        one == other,
{
}

proof fn legacy_wire_evidence_has_unique_result<'a, T, F: FnOnce(T) -> (Option<&'a str>, Option<&'a str>)>(
    envelope: LegacyWireEnvelope<T>,
    uses_wire: bool,
    deployment: &str,
    digest: &str,
    read_fields: F,
    one: LegacyWireEvidence,
    other: LegacyWireEvidence,
)
    requires
        legacy_wire_evidence_one_answer(envelope, uses_wire, read_fields),
        creation_legacy_wire(envelope, uses_wire, deployment, digest, read_fields, one),
        creation_legacy_wire(envelope, uses_wire, deployment, digest, read_fields, other),
    ensures
        one == other,
{
}

}
