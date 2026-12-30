use cma_core_store::{
    agent_log_reader_rules::{AdmissionRead, PublicationBinding},
    agent_log_storage::publication_admission::rules::{
        binding, identity_frame, permits, receipt_inputs_fit, receipt_valid, request_valid,
        AdmissionKind, DigestKind, Fingerprint, GateName, GateProof, IdentityPart,
        Request, Stored,
    },
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub fn request_requires_digest_bounds_and_a_parsed_timestamp(key: &str, time: &str)
    requires 0 < key.spec_bytes().len() <= 512, time.spec_bytes().len() <= 64
{
    proof {
        reveal_strlit("");
        assert(""@ =~= Seq::<char>::empty());
        assert(encode_utf8(Seq::<char>::empty()).len() == 0) by (compute);
    }
    let bytes: &[u8] = &[0u8; 32];
    let request = Request { key, appended_at: time, digest: Fingerprint { kind: DigestKind::Generic, bytes }};
    let valid = request_valid(&request, true);
    let bad_time = request_valid(&request, false);
    let bad_digest = Request { key, appended_at: time, digest: Fingerprint { kind: DigestKind::Driver(4), bytes }};
    let wrong_subtype = request_valid(&bad_digest, true);
    let empty = Request { key: "", appended_at: time, digest: Fingerprint { kind: DigestKind::Generic, bytes }};
    let missing_key = request_valid(&empty, true);
    assert(valid && !bad_time && !wrong_subtype && !missing_key); // checks exact_publication_request with publication_admission_rules_client::request_requires_digest_bounds_and_a_parsed_timestamp in agent_log_strand_c::publication_admission_preserves_the_wire_record
}

pub fn frame_uses_utf8_byte_lengths_and_the_original_fields() {
    proof {
        reveal_strlit("é");
        reveal_strlit("猫");
        assert("é"@ =~= seq!['é']);
        assert("猫"@ =~= seq!['猫']);
        assert(encode_utf8(seq!['é']).len() == 2) by (compute);
        assert(encode_utf8(seq!['猫']).len() == 3) by (compute);
    }
    let frame = identity_frame("é", "inc", "猫");
    let ghost exact = (frame.parts@[0] matches IdentityPart::ByteLength(size) && size == 2)
        && (frame.parts@[1] matches IdentityPart::Text(value) && value@ == "é"@)
        && (frame.parts@[2] matches IdentityPart::Text(value) && value@ == "inc"@)
        && (frame.parts@[3] matches IdentityPart::ByteLength(size) && size == 3)
        && (frame.parts@[4] matches IdentityPart::Text(value) && value@ == "猫"@)
        && frame.separator@ == ":"@;
    assert(exact); // checks publication_identity_frame with publication_admission_rules_client::frame_uses_utf8_byte_lengths_and_the_original_fields in agent_log_strand_c::publication_admission_preserves_the_wire_record
}

fn receipt<'a>(
    kind: AdmissionKind, recovery: Option<GateProof>, sequence: i64, identity: (&'a str, &'a str),
) -> (result: Stored<'a>)
    requires identity.0.spec_bytes().len() == 1, identity.1.spec_bytes().len() == 64
    ensures
        result.id@ == "record"@, result.format == 1,
        result.agent.spec_bytes().len() == 1, result.incarnation.spec_bytes().len() == 64,
        result.owner.spec_bytes().len() == 1, result.revision == 2, result.sequence == sequence,
        result.request.key.spec_bytes().len() == 1, result.request.appended_at.spec_bytes().len() == 1,
        result.request.digest.kind is Generic, result.request.digest.bytes@.len() == 32,
        result.kind == kind, result.writer.name is Segments, result.writer.revision == 1,
        result.recovery == recovery
{
    Stored {
        id: "record", format: 1, agent: identity.0,
        incarnation: identity.1,
        owner: identity.0, revision: 2, sequence, kind, recovery,
        writer: GateProof { name: GateName::Segments, revision: 1 },
        request: Request { key: identity.0, appended_at: identity.0, digest: Fingerprint {
            kind: DigestKind::Generic, bytes: &[0u8; 32],
        }},
    }
}

pub fn receipt_preflight_bounds_the_stored_position(identity: (&str, &str))
    requires identity.0.spec_bytes().len() == 1, identity.1.spec_bytes().len() == 64
{
    proof {
        reveal_strlit("");
        assert(""@ =~= Seq::<char>::empty());
        assert(encode_utf8(Seq::<char>::empty()).len() == 0) by (compute);
    }
    let mut missing_key = receipt(AdmissionKind::Rollover, None, 8, identity);
    missing_key.request.key = "";
    let empty = receipt_inputs_fit(&missing_key);
    assert(!empty); // checks publication_receipt_inputs with publication_admission_rules_client::receipt_preflight_bounds_the_stored_position in agent_log_strand_c::publication_admission_preserves_the_wire_record
}

pub fn receipt_preflight_refuses_the_first_out_of_range_sequence(identity: (&str, &str))
    requires identity.0.spec_bytes().len() == 1, identity.1.spec_bytes().len() == 64
{
    let valid = receipt(AdmissionKind::Rollover, None, 9_007_199_254_740_991, identity);
    let overflow = receipt(AdmissionKind::Rollover, None, 9_007_199_254_740_992, identity);
    let okay = receipt_inputs_fit(&valid);
    let too_far = receipt_inputs_fit(&overflow);
    assert(okay && !too_far);
}

pub fn receipt_binds_identity_and_capacity_recovery_authority(identity: (&str, &str))
    requires identity.0.spec_bytes().len() == 1, identity.1.spec_bytes().len() == 64
{
    proof { reveal_strlit("record"); reveal_strlit("bad"); }
    let ordinary = receipt(AdmissionKind::Rollover, None, 8, identity);
    let valid = receipt_valid(&ordinary, "record", true, true);
    let wrong_id = receipt_valid(&ordinary, "bad", true, true);
    assert(valid && !wrong_id); // checks exact_publication_receipt with publication_admission_rules_client::receipt_binds_identity_and_capacity_recovery_authority in agent_log_strand_c::publication_admission_preserves_the_wire_record
}

pub fn receipt_needs_a_parsed_time_and_matching_recovery_proof(identity: (&str, &str))
    requires identity.0.spec_bytes().len() == 1, identity.1.spec_bytes().len() == 64
{
    let ordinary = receipt(AdmissionKind::Rollover, None, 8, identity);
    let recovery = receipt(AdmissionKind::CapacityRecovery, None, 8, identity);
    let admitted = receipt(AdmissionKind::CapacityRecovery, Some(GateProof { name: GateName::CapacityRecovery, revision: 1 }), 8, identity);
    let wrong_time = receipt_valid(&ordinary, "record", true, false);
    let no_proof = receipt_valid(&recovery, "record", true, true);
    let proof = receipt_valid(&admitted, "record", true, true);
    assert(!wrong_time && !no_proof && proof);
}

pub fn foreign_identity_and_wrong_fingerprint_have_distinct_refusals() {
    proof { reveal_strlit("agent"); reveal_strlit("other"); }
    let stored = PublicationBinding { agent: "agent", incarnation: "inc", owner: "owner", key: "key", appended_at: "time" };
    let foreign = PublicationBinding { agent: "other", incarnation: "inc", owner: "owner", key: "key", appended_at: "time" };
    let corrupt = binding(&stored, &foreign, Fingerprint {kind: DigestKind::Generic, bytes: &[1]}, Fingerprint {kind: DigestKind::Generic, bytes: &[2]});
    let conflict = binding(&stored, &stored, Fingerprint {kind: DigestKind::Generic, bytes: &[1]}, Fingerprint {kind: DigestKind::Generic, bytes: &[2]});
    let current = binding(&stored, &stored, Fingerprint {kind: DigestKind::Generic, bytes: &[1]}, Fingerprint {kind: DigestKind::Generic, bytes: &[1]});
    let wrong_kind = binding(&stored, &stored, Fingerprint {kind: DigestKind::Reserved(1), bytes: &[1]}, Fingerprint {kind: DigestKind::UserDefined(1), bytes: &[1]});
    assert(corrupt is Corrupt && conflict is Conflict && current is Current && wrong_kind is Conflict); // checks exact_publication_binding with publication_admission_rules_client::foreign_identity_and_wrong_fingerprint_have_distinct_refusals in agent_log_strand_c::publication_admission_permits_only_the_bound_request_and_live_position
}

pub fn permit_requires_same_kind_and_observed_position() {
    let kind = AdmissionKind::Rollover;
    let exact = permits(AdmissionRead::Current, kind, kind, (8, 9), (8, 9));
    let wrong = permits(AdmissionRead::Current, kind, AdmissionKind::Activation, (8, 9), (8, 9));
    let stale = permits(AdmissionRead::Current, kind, kind, (8, 9), (8, 8));
    let conflict = permits(AdmissionRead::Conflict, kind, kind, (8, 9), (8, 9));
    assert(exact && !wrong && !stale && !conflict); // checks exact_publication_permit with publication_admission_rules_client::permit_requires_same_kind_and_observed_position in agent_log_strand_c::publication_admission_permits_only_the_bound_request_and_live_position
}

}
