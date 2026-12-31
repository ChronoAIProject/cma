use cma_core_store::{
    agent_log_reader_rules::{AdmissionRead, PublicationBinding},
    agent_log_storage::publication_admission::rules::{
        admission_kind_name, binding, gate_name, identity_frame, permits, receipt_inputs_fit,
        receipt_valid, request_valid, stored_admission_kind, stored_gate,
        AdmissionKind, DigestKind, Fingerprint, GateName, GateProof,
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
    proof {
        reveal_strlit("inc");
        reveal_strlit(":");
        reveal_strlit("2:é:inc:3:猫");
        reveal_with_fuel(cma_runtime_wire::agent_process_identity::unsigned_decimal_representation, 2);
    }
    assert(frame@ == "2:é:inc:3:猫"@); // checks publication_identity_frame with publication_admission_rules_client::frame_uses_utf8_byte_lengths_and_the_original_fields in agent_log_strand_c::publication_admission_preserves_the_wire_record
}

fn receipt<'a>(
    kind: AdmissionKind, recovery: Option<GateProof>, sequence: i64, identity: (&'a str, &'a str, &'a str),
) -> (result: Stored<'a>)
    requires identity.0.spec_bytes().len() == 1, identity.1.spec_bytes().len() == 64
    ensures
        result.id@ == identity.2@, result.format == 1,
        result.agent@ == identity.0@, result.agent.spec_bytes().len() == 1,
        result.incarnation@ == identity.1@, result.incarnation.spec_bytes().len() == 64,
        result.owner.spec_bytes().len() == 1, result.revision == 2, result.sequence == sequence,
        result.request.key@ == identity.0@, result.request.key.spec_bytes().len() == 1,
        result.request.appended_at.spec_bytes().len() == 1,
        result.request.digest.kind is Generic, result.request.digest.bytes@.len() == 32,
        result.kind == kind, result.writer.name is Segments, result.writer.revision == 1,
        result.recovery == recovery
{
    Stored {
        id: identity.2, format: 1, agent: identity.0,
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
    let mut missing_key = receipt(AdmissionKind::Rollover, None, 8, (identity.0, identity.1, "unused"));
    missing_key.request.key = "";
    let empty = receipt_inputs_fit(&missing_key);
    assert(!empty); // checks publication_receipt_inputs with publication_admission_rules_client::receipt_preflight_bounds_the_stored_position in agent_log_strand_c::publication_admission_preserves_the_wire_record
}

pub fn receipt_preflight_refuses_the_first_out_of_range_sequence(identity: (&str, &str))
    requires identity.0.spec_bytes().len() == 1, identity.1.spec_bytes().len() == 64
{
    let valid = receipt(AdmissionKind::Rollover, None, 9_007_199_254_740_991, (identity.0, identity.1, "unused"));
    let overflow = receipt(AdmissionKind::Rollover, None, 9_007_199_254_740_992, (identity.0, identity.1, "unused"));
    let okay = receipt_inputs_fit(&valid);
    let too_far = receipt_inputs_fit(&overflow);
    assert(okay && !too_far);
}

pub fn receipt_binds_identity_and_capacity_recovery_authority(incarnation: &str)
    requires incarnation.spec_bytes().len() == 64
{
    let agent = "a";
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit(":");
        assert("a"@ =~= seq!['a']);
        assert("b"@ =~= seq!['b']);
        assert(encode_utf8(seq!['a']).len() == 1) by (compute);
        assert(encode_utf8(seq!['b']).len() == 1) by (compute);
        reveal_with_fuel(cma_runtime_wire::agent_process_identity::unsigned_decimal_representation, 2);
    }
    let id = identity_frame(agent, incarnation, agent);
    let ordinary = receipt(AdmissionKind::Rollover, None, 8, (agent, incarnation, id.as_str()));
    let mut foreign = receipt(AdmissionKind::Rollover, None, 8, (agent, incarnation, id.as_str()));
    foreign.request.key = "b";
    let valid = receipt_valid(&ordinary, true, true);
    let wrong_id = receipt_valid(&foreign, true, true);
    proof { assert(id@.last() == 'a'); }
    assert(valid && !wrong_id); // checks exact_publication_receipt with publication_admission_rules_client::receipt_binds_identity_and_capacity_recovery_authority in agent_log_strand_c::publication_admission_preserves_the_wire_record
}

pub fn receipt_needs_a_parsed_time_and_matching_recovery_proof(identity: (&str, &str))
    requires identity.0.spec_bytes().len() == 1, identity.1.spec_bytes().len() == 64
{
    let id = identity_frame(identity.0, identity.1, identity.0);
    let parts = (identity.0, identity.1, id.as_str());
    let ordinary = receipt(AdmissionKind::Rollover, None, 8, parts);
    let recovery = receipt(AdmissionKind::CapacityRecovery, None, 8, parts);
    let admitted = receipt(AdmissionKind::CapacityRecovery, Some(GateProof { name: GateName::CapacityRecovery, revision: 1 }), 8, parts);
    let wrong_time = receipt_valid(&ordinary, true, false);
    let no_proof = receipt_valid(&recovery, true, true);
    let proof = receipt_valid(&admitted, true, true);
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

pub fn each_gate_keeps_its_stored_name() {
    let segments = gate_name(GateName::Segments);
    let recovery = gate_name(GateName::CapacityRecovery);
    assert(segments@ == "agent_log_segments_v1"@ && recovery@ == "agent_log_capacity_recovery_v1"@); // checks stored_gate_name with publication_admission_rules_client::each_gate_keeps_its_stored_name in agent_log_strand_c::publication_admission_preserves_the_wire_record
}

pub fn a_gate_is_read_only_from_its_name(name: &str) {
    proof {
        reveal_strlit("agent_log_segments_v1");
        reveal_strlit("agent_log_capacity_recovery_v1");
        assert("agent_log_segments_v1"@.len() != "agent_log_capacity_recovery_v1"@.len());
    }
    let segments = stored_gate("agent_log_segments_v1");
    let recovery = stored_gate("agent_log_capacity_recovery_v1");
    let any = stored_gate(name);
    assert(segments == Some(GateName::Segments) && recovery == Some(GateName::CapacityRecovery) && (any == Some(GateName::Segments) ==> name@ == "agent_log_segments_v1"@)); // checks gate_from_stored_name with publication_admission_rules_client::a_gate_is_read_only_from_its_name in stored_enum::stored_names_keep_both_forms_of_the_derived_reader
}

pub fn each_admission_kind_keeps_its_stored_name() {
    let activation = admission_kind_name(AdmissionKind::Activation);
    let rollover = admission_kind_name(AdmissionKind::Rollover);
    let recovery = admission_kind_name(AdmissionKind::CapacityRecovery);
    assert(activation@ == "activation"@ && rollover@ == "rollover"@ && recovery@ == "capacity_recovery"@); // checks stored_kind_name with publication_admission_rules_client::each_admission_kind_keeps_its_stored_name in stored_enum::stored_names_are_written_as_before
}

pub fn an_admission_kind_is_read_only_from_its_name(name: &str) {
    proof {
        reveal_strlit("activation");
        reveal_strlit("rollover");
        reveal_strlit("capacity_recovery");
        assert("activation"@.len() != "rollover"@.len());
        assert("activation"@.len() != "capacity_recovery"@.len());
        assert("rollover"@.len() != "capacity_recovery"@.len());
    }
    let activation = stored_admission_kind("activation");
    let rollover = stored_admission_kind("rollover");
    let recovery = stored_admission_kind("capacity_recovery");
    let any = stored_admission_kind(name);
    assert(activation == Some(AdmissionKind::Activation) && rollover == Some(AdmissionKind::Rollover) && recovery == Some(AdmissionKind::CapacityRecovery) && (any == Some(AdmissionKind::Rollover) ==> name@ == "rollover"@)); // checks kind_from_stored_name with publication_admission_rules_client::an_admission_kind_is_read_only_from_its_name in stored_enum::stored_names_keep_both_forms_of_the_derived_reader
}

}
