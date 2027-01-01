use vstd::prelude::proof;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn sandbox_namespace(bytes: Seq<u8>) -> bool {
    bytes.take(4) =~= seq![115u8, 98u8, 120u8, 95u8]
}

pub open spec fn sandbox_id_character(byte: u8) -> bool {
    (48 <= byte <= 57) || (65 <= byte <= 90) || (97 <= byte <= 122) || byte == 45 || byte == 95
}

pub open spec fn creation_sandbox_id(id: &str, valid: bool) -> bool {
    let bytes = id.spec_bytes();
    valid == (5 <= bytes.len() <= 68 && sandbox_namespace(bytes)
        && forall |i: int| 4 <= i < bytes.len() ==> sandbox_id_character(#[trigger] bytes[i]))
}

pub open spec fn creation_publishable(id: &str, sandbox_only: bool, linked: bool, publishable: bool) -> bool {
    publishable == (creation_sandbox_id(id, true) && (sandbox_only || linked))
}

pub open spec fn creation_linked_pending(status: &str, result: PendingEvidence) -> bool {
    let live = Set::empty().insert("queued"@).insert("running"@).insert("ready"@).insert("waiting_for_connection"@);
    &&& (result is InProgress) == live.contains(status@)
    &&& (result is RecoveryRequired) == (status@ == "failed"@)
}

pub open spec fn creation_unlinked_pending(until: i64, now: i64, result: bool) -> bool {
    result == (now < until)
}

pub open spec fn creation_lookup_matches_record(
    claim: Option<&str>, requested: Option<&str>, stored: Option<&str>, result: bool,
) -> bool {
    result == (claim is None && (requested matches Some(id) ==>
        (stored matches Some(operation) && operation@ == id@)))
}

pub open spec fn creation_requested_identifier_matches(
    requested: Option<&str>, stored: Option<&str>, result: bool,
) -> bool {
    result == (requested matches Some(id) ==> (stored matches Some(actual) && id@ == actual@))
}

pub open spec fn creation_lookup_allows_coverage(
    claim: Option<&str>, requested: Option<&str>, result: bool,
) -> bool {
    !result == (claim is Some || requested is Some)
}

pub open spec fn creation_legacy_origin(
    owner: &str, operation: &str, origin: RetainedCreationOrigin,
    saved_sandbox_id: Option<&str>, result: Option<&str>,
) -> bool {
    let bound = creation_sandbox_id(origin.sandbox_id, true)
        && origin.owner@ == owner@ && origin.kind@ == "lifecycle"@
        && origin.operation@ == operation@
        && (saved_sandbox_id matches Some(saved) ==> saved@ == origin.sandbox_id@);
    result == if bound { Some(origin.sandbox_id) } else { None }
}

#[verifier::prophetic]
pub open spec fn creation_owner_day_coverage<F: FnOnce() -> Option<u64>>(
    day: i64, status: Option<&str>, request_seconds: F, result: Option<bool>,
) -> bool {
    match status {
        None => result is None,
        Some(value) if value@ != "completed"@ => result == Some(false),
        Some(_) => exists |observed: Option<u64>| #[trigger] request_seconds.ensures((), observed)
            && match observed {
                Some(seconds) => result == Some(day as int > seconds as int / 86_400),
                None => result is None,
            },
    }
}

pub open spec fn creation_legacy_receipt(
    observed: RetainedReceipt, result: Option<Option<&[u8]>>,
) -> bool {
    match observed {
        RetainedReceipt::Absent => result == Some(None),
        RetainedReceipt::Generic(bytes) if bytes@.len() <= 65_536 => result == Some(Some(bytes)),
        _ => result is None,
    }
}

pub open spec fn creation_legacy_claim_visible(
    expired: Option<bool>, outcome: Option<&str>, retained: Option<bool>, result: Option<bool>,
) -> bool {
    let has_no_receipt = outcome matches Some(tag) && (tag@ == "null"@ || tag@ == "missing"@);
    let has_retained_binary = outcome matches Some(tag) && tag@ == "binData"@
        && retained == Some(true);
    if expired == Some(true) {
        result == Some(false)
    } else if expired == Some(false) && (has_no_receipt || has_retained_binary) {
        result == Some(true)
    } else {
        result is None
    }
}

pub open spec fn creation_has_no_existing_target(
    sandbox_target: bool, workspace_target: bool, allowed: bool,
) -> bool {
    !allowed == (sandbox_target || workspace_target)
}

#[verifier::prophetic]
pub open spec fn creation_legacy_absence<'a, F: FnOnce() -> Option<&'a str>>(
    saved_sandbox: Option<&str>, status: F, result: Option<bool>,
) -> bool {
    if saved_sandbox.is_some() {
        result == Some(false)
    } else {
        exists |observed: Option<&'a str>| #[trigger] status.ensures((), observed)
            && match observed {
                None => result is None,
                Some(value) => result == Some(
                    Set::empty().insert("queued"@).insert("running"@).insert("ready"@)
                        .insert("waiting_for_connection"@).contains(value@)),
            }
    }
}

#[verifier::prophetic]
pub open spec fn creation_legacy_wire<'a, T, F: FnOnce(T) -> (Option<&'a str>, Option<&'a str>)>(
    envelope: LegacyWireEnvelope<T>, uses_wire: bool, deployment: &str, digest: &str,
    read_fields: F, result: LegacyWireEvidence,
) -> bool {
    match envelope {
        LegacyWireEnvelope::Malformed => result is Malformed,
        LegacyWireEnvelope::Present(stored) if uses_wire => {
            exists |observed: (Option<&'a str>, Option<&'a str>)|
                #[trigger] read_fields.ensures((stored,), observed) && {
                let same_deployment = observed.0 matches Some(value) && value@ == deployment@;
                let same_digest = observed.1 matches Some(value) && value@ == digest@;
                &&& ((result is Exact) <==> (same_deployment && same_digest))
                &&& ((result is Malformed) <==> (observed.0.is_none()
                    || (same_deployment && observed.1.is_none())))
                &&& !(result is Unavailable)
            }
        },
        _ => result is Unavailable,
    }
}

pub open spec fn creation_legacy_claim_lookup(owner: &str, key: &str, plan: LegacyClaimLookup) -> bool {
    &&& plan.compound_id@ == "_id"@
    &&& plan.subject.0@ == "subject"@ && plan.subject.1@ == owner@
    &&& plan.operation.0@ == "operation"@ && plan.operation.1@ == "sandbox:create"@
    &&& plan.key.0@ == "key"@ && plan.key.1@ == key@
}

pub open spec fn creation_legacy_bootstrap_lookup(
    owner: &str, key: &str, plan: LegacyBootstrapLookup,
) -> bool {
    &&& plan.owner.0@ == "owner"@ && plan.owner.1@ == owner@
    &&& plan.key.0@ == "key"@ && plan.key.1@ == key@
}

pub open spec fn creation_legacy_origin_lookup(
    owner: &str, operation: &str, plan: LegacyOriginLookup,
) -> bool {
    &&& plan.owner.0@ == "owner"@ && plan.owner.1@ == owner@
    &&& plan.kind.0@ == "origin_type"@ && plan.kind.1@ == "lifecycle"@
    &&& plan.operation.0@ == "origin_operation_id"@ && plan.operation.1@ == operation@
    &&& plan.projection@[0]@ == "_id"@ && plan.projection@[1]@ == "document_schema_version"@
    &&& plan.projection@[2]@ == "record.owner"@ && plan.projection@[3]@ == "record.origin"@
    &&& plan.include == 1
}

#[verifier::prophetic]
pub open spec fn retained_owner_day_coverage_one_answer<F: FnOnce() -> Option<u64>>(
    status: Option<&str>, request_seconds: F,
) -> bool {
    (status matches Some(value) && value@ == "completed"@) ==> {
        &&& request_seconds.requires(())
        &&& exists |answer: Option<u64>| #[trigger] request_seconds.ensures((), answer)
        &&& forall |one: Option<u64>, other: Option<u64>|
            #[trigger] request_seconds.ensures((), one) && #[trigger] request_seconds.ensures((), other)
                ==> one == other
    }
}

#[verifier::prophetic]
pub open spec fn legacy_origin_absence_one_answer<'a, F: FnOnce() -> Option<&'a str>>(
    saved_sandbox: Option<&str>, status: F,
) -> bool {
    (saved_sandbox.is_none()) ==> {
        &&& status.requires(())
        &&& exists |answer: Option<&'a str>| #[trigger] status.ensures((), answer)
        &&& forall |one: Option<&'a str>, other: Option<&'a str>|
            #[trigger] status.ensures((), one) && #[trigger] status.ensures((), other)
                ==> one == other
    }
}

#[verifier::prophetic]
pub open spec fn legacy_wire_evidence_one_answer<'a, T, F: FnOnce(T) -> (Option<&'a str>, Option<&'a str>)>(
    envelope: LegacyWireEnvelope<T>, uses_wire: bool, read_fields: F,
) -> bool {
    match envelope {
        LegacyWireEnvelope::Present(stored) if uses_wire => {
            &&& read_fields.requires((stored,))
            &&& exists |answer: (Option<&'a str>, Option<&'a str>)| #[trigger] read_fields.ensures((stored,), answer)
            &&& forall |one: (Option<&'a str>, Option<&'a str>), other: (Option<&'a str>, Option<&'a str>)|
                #[trigger] read_fields.ensures((stored,), one) && #[trigger] read_fields.ensures((stored,), other)
                    ==> one == other
        },
        _ => true,
    }
}
}
