//! Check the ACP outcomes independently of the provider codec.

use cma_sandbox_adapter::acp_settings_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

fn acp_model_id_client() {
    proof! {
        reveal_strlit("abc");
        reveal_strlit("");
        reveal_strlit(" model");
        reveal_strlit("a\u{85}b");
        assert("abc".spec_bytes().len() == 3) by (compute);
        assert("abc"@ =~= seq!['a', 'b', 'c']);
        assert(!'a'.is_whitespace() && !'c'.is_whitespace());
        assert forall|i: int| 0 <= i < "abc"@.len() implies
            (32 <= ((#[trigger] "abc"@[i]) as u32) && ("abc"@[i] as u32) < 127) by {
            assert(i == 0 || i == 1 || i == 2);
        }
        assert("a\u{85}b"@.len() == 3 && "a\u{85}b"@[1] as u32 == 133);
    }
    let accepted = model_id_allowed("abc");
    assert(accepted); // checks acp_model_id_rule with acp_settings::acp_model_id_client in hosted::live::acp_settings::validation_tests::acp_model_id_preserves_unicode_and_utf8_bounds
    let empty = model_id_allowed("");
    assert(!empty);
    let padded = model_id_allowed(" model");
    assert(!padded);
    let control = model_id_allowed("a\u{85}b");
    assert(!control);
}

fn acp_effort_ack_client() {
    proof! {
        reveal_strlit("reasoning_effort");
        reveal_strlit("another_option");
        reveal_strlit("low");
        reveal_strlit("high");
    }
    let split = [
        (Some("reasoning_effort"), Some("low")),
        (Some("another_option"), Some("high")),
    ];
    let refused = effort_acknowledged(split.into_iter(), "high");
    assert(!refused); // checks acp_effort_ack_rule with acp_settings::acp_effort_ack_client in hosted::live::acp_settings::validation_tests::acp_effort_ack_must_use_one_well_formed_option
    let exact = [(Some("another_option"), None), (Some("reasoning_effort"), Some("high"))];
    let accepted = effort_acknowledged(exact.into_iter(), "high");
    assert(accepted);
    let missing = effort_acknowledged([(Some("reasoning_effort"), None)].into_iter(), "high");
    assert(!missing);
}

fn acp_model_reply_client() {
    let refused = model_reply(ModelObservation::Rejected);
    assert(refused is Unsupported); // checks acp_model_reply_rule with acp_settings::acp_model_reply_client in hosted::live::acp::tests::settings_tests::rejected_model_has_no_configuration_effect_and_keeps_writer_usable
    let accepted = model_reply(ModelObservation::Acknowledged);
    assert(accepted is SetEffort);
    let unavailable = model_reply(ModelObservation::Failed);
    assert(unavailable is Propagate);
}

fn acp_instruction_payload_client() {
    let bytes = [97u8, 0u8, 98u8];
    let embedded = bytes.as_slice();
    assert(embedded@.contains(0u8));
    let rejected = instruction_payload_allowed(embedded);
    assert(!rejected); // checks acp_instruction_payload_rule with acp_settings::acp_instruction_payload_client in hosted::live::acp_settings::validation_tests::acp_instruction_payload_checks_before_asking_the_provider
    let bytes = [97u8, 98u8];
    let nonzero = bytes.as_slice();
    assert(!nonzero@.contains(0u8));
    let accepted = instruction_payload_allowed(nonzero);
    assert(accepted);
    let empty = instruction_payload_allowed(b"");
    assert(empty);
}

fn acp_instruction_support_client() {
    let absent = instruction_support(false);
    assert(absent is Unsupported); // checks acp_instruction_support_rule with acp_settings::acp_instruction_support_client in hosted::live::acp::tests::settings_tests::retained_runtime_without_instruction_extension_refuses_before_any_setting_write
    let positive = instruction_support(true);
    assert(positive is Supported);
}

fn acp_instruction_error_prefix_client(detail: &str) {
    let other_category = instruction_error_prefix(InstructionRefusal::Other);
    assert(other_category is None); // checks acp_instruction_error_prefix_rule with acp_settings::acp_instruction_error_prefix_client in hosted::live::acp_settings::validation_tests::acp_legacy_instruction_recovery_keeps_the_exact_method_and_error_shape
    let result = instruction_error_prefix(InstructionRefusal::Rejected(detail));
    assert(result == if detail.spec_bytes().len() >= 24
        && detail.spec_bytes().take(24) =~= b"cma/agent-instructions: "@ {
        Some(detail)
    } else {
        None
    });
}

fn acp_instruction_prefix_bytes_client() {
    let other = instruction_prefix_matches(b"cma/agent-instructions:");
    assert(!other); // checks acp_instruction_prefix_bytes_rule with acp_settings::acp_instruction_prefix_bytes_client in hosted::live::acp_settings::validation_tests::acp_legacy_instruction_recovery_keeps_the_exact_method_and_error_shape
    let exact = instruction_prefix_matches(b"cma/agent-instructions: ");
    assert(exact);
}

fn acp_legacy_instruction_error_client() {
    let wrong_code = legacy_instruction_error(InstructionError {
        fields: Some(3), code: Some(-32602), message: Some("Internal error"),
        data_fields: Some(1), details: Some("Cannot read properties of undefined (reading 'replace')"),
    });
    assert(!wrong_code); // checks acp_legacy_instruction_error_rule with acp_settings::acp_legacy_instruction_error_client in hosted::live::acp_settings::validation_tests::acp_legacy_instruction_recovery_keeps_the_exact_method_and_error_shape
    let exact = legacy_instruction_error(InstructionError {
        fields: Some(3), code: Some(-32603), message: Some("Internal error"),
        data_fields: Some(1), details: Some("Cannot read properties of undefined (reading 'replace')"),
    });
    assert(exact);
}

fn acp_instruction_ack_client(session: &str, digest: &str) {
    proof! {
        reveal_strlit("original");
        reveal_strlit("foreign");
    }
    let negative = instruction_acknowledged(
        InstructionAck { applied: Some(false), session: Some(session), digest: Some(digest) },
        session, digest,
    );
    assert(!negative); // checks acp_instruction_ack_rule with acp_settings::acp_instruction_ack_client in hosted::live::acp_settings::validation_tests::acp_instruction_ack_needs_positive_application_session_and_digest
    let accepted = instruction_acknowledged(
        InstructionAck { applied: Some(true), session: Some(session), digest: Some(digest) },
        session, digest,
    );
    assert(accepted);
    let foreign = instruction_acknowledged(
        InstructionAck { applied: Some(true), session: Some("foreign"), digest: Some(digest) },
        "original", digest,
    );
    assert(!foreign);
}

}
