use cma_sandbox_adapter::acp_credit_evidence::{
    gateway_credit_body_start, gateway_credit_refused, gateway_credit_signed_code,
    gateway_credit_symbol, gateway_credit_unsigned_code,
};
use vstd::prelude::*;

verus! {

pub fn check_gateway_credit_symbol() {
    let exact = gateway_credit_symbol("insufficient_credits");
    let other = gateway_credit_symbol("Insufficient_credits");
    proof {
        reveal_strlit("insufficient_credits");
        reveal_strlit("Insufficient_credits");
    }
    assert(!other); // checks gateway_credit_symbol_rule with acp_credit_evidence_client::check_gateway_credit_symbol in acp_credit_evidence::streamed_credit_symbol_requires_exact_case
    assert(exact);
}

pub fn check_gateway_credit_unsigned_code() {
    let exact = gateway_credit_unsigned_code(11_300);
    let other = gateway_credit_unsigned_code(11_301);
    assert(!other); // checks gateway_credit_unsigned_code_rule with acp_credit_evidence_client::check_gateway_credit_unsigned_code in acp_credit_evidence::streamed_unsigned_credit_code_keeps_the_exact_value
    assert(exact);
}

pub fn check_gateway_credit_signed_code() {
    let exact = gateway_credit_signed_code(11_300);
    let wrong_sign = gateway_credit_signed_code(-11_300);
    assert(!wrong_sign); // checks gateway_credit_signed_code_rule with acp_credit_evidence_client::check_gateway_credit_signed_code in acp_credit_evidence::streamed_signed_credit_code_rejects_the_negative
    assert(exact);
}


pub fn check_gateway_credit_stream() {
    use cma_sandbox_adapter::acp_credit_evidence::*;
    let key = gateway_credit_field("error");
    assert(key is Error); // checks gateway_credit_field_rule with acp_credit_evidence_client::check_gateway_credit_stream in acp_credit_evidence::streaming_credit_fields_replace_only_the_named_value
    let other = gateway_credit_field("error_code");
    assert(other is Code);

    let misplaced = gateway_credit_field_matches(GatewayCreditField::Error, GatewayCreditValue::Unsigned(11_300));
    assert(!misplaced); // checks gateway_credit_field_value_rule with acp_credit_evidence_client::check_gateway_credit_stream in acp_credit_evidence::streaming_credit_fields_replace_only_the_named_value
    let exact = gateway_credit_field_matches(GatewayCreditField::Code, GatewayCreditValue::Signed(11_300));
    assert(exact);

    let cleared = gateway_credit_record_field((true, true), GatewayCreditField::Code, false);
    assert(cleared == (true, false)); // checks gateway_credit_record_field_rule with acp_credit_evidence_client::check_gateway_credit_stream in acp_credit_evidence::streaming_credit_fields_replace_only_the_named_value
    let preserved = gateway_credit_record_field((false, true), GatewayCreditField::Other, true);
    assert(preserved == (false, true));

    let confirmed = gateway_credit_fields_match((true, true));
    assert(confirmed); // checks gateway_credit_fields_result_rule with acp_credit_evidence_client::check_gateway_credit_stream in acp_credit_evidence::streaming_credit_fields_replace_only_the_named_value
    let absent = gateway_credit_fields_match((true, false));
    assert(!absent);

    let maximum = gateway_credit_body_within_bound(4_194_304);
    assert(maximum); // checks gateway_credit_body_bound_rule with acp_credit_evidence_client::check_gateway_credit_stream in acp_credit_evidence::streaming_credit_fields_replace_only_the_named_value
    let oversized = gateway_credit_body_within_bound(4_194_305);
    assert(!oversized);
}

pub fn check_gateway_credit_parsed(parsed: Option<bool>) {
    use cma_sandbox_adapter::acp_credit_evidence::gateway_credit_parsed;

    let result = gateway_credit_parsed(parsed);
    assert(result == (parsed == Some(true)));
    let missing_or_malformed = gateway_credit_parsed(None);
    let different_or_incomplete = gateway_credit_parsed(Some(false));
    let confirmed = gateway_credit_parsed(Some(true));
    assert(!missing_or_malformed && !different_or_incomplete && confirmed); // checks gateway_credit_parsed_rule with acp_credit_evidence_client::check_gateway_credit_parsed in acp_credit_evidence::streaming_credit_requires_confirmed_parsed_discriminators
}

pub fn check_gateway_credit_observed_field(fields: (bool, bool)) {
    use cma_sandbox_adapter::acp_credit_evidence::*;

    let replaced_code = gateway_credit_record_observed(
        fields, GatewayCreditField::Code, GatewayCreditValue::Text("11300"),
    );
    let confirmed_code = gateway_credit_record_observed(
        (false, false), GatewayCreditField::Code, GatewayCreditValue::Unsigned(11_300),
    );
    let unknown = gateway_credit_record_observed(
        (true, false), GatewayCreditField::Other, GatewayCreditValue::Unsigned(11_300),
    );
    assert(replaced_code == (fields.0, false) && confirmed_code == (false, true) && unknown == (true, false)); // checks gateway_credit_observed_field_rule with acp_credit_evidence_client::check_gateway_credit_observed_field in acp_credit_evidence::streaming_credit_uses_the_actual_occurrence
}

pub fn check_gateway_credit_refusal(error: Option<&str>, code: Option<u64>) {
    let confirmed = gateway_credit_refused(error, code);
    assert(confirmed ==> code == Some(11_300)); // checks gateway_credit_refusal_rule with acp_credit_evidence_client::check_gateway_credit_refusal in acp_credit_evidence::credit_refusal_requires_both_exact_gateway_fields
    assert(confirmed ==> error is Some && error->0@ == "insufficient_credits"@);
    assert(error is Some && error->0@ == "insufficient_credits"@ && code == Some(11_300) ==> confirmed);
    let accepted = gateway_credit_refused(Some("insufficient_credits"), Some(11_300));
    let different = gateway_credit_refused(Some("payment_required"), Some(11_300));
    proof {
        reveal_strlit("insufficient_credits");
        reveal_strlit("payment_required");
    }
    assert(accepted && !different);
}

pub fn check_gateway_credit_envelope(message: &[u8]) {
    let offset = gateway_credit_body_start(message);
    assert(offset is Some ==> offset->0 == 39); // checks gateway_credit_envelope_rule with acp_credit_evidence_client::check_gateway_credit_envelope in acp_credit_evidence::credit_envelope_returns_its_exact_ascii_suffix_offset
    let ghost expected = seq![117u8, 110, 101, 120, 112, 101, 99, 116, 101, 100, 32,
        115, 116, 97, 116, 117, 115, 32, 52, 48, 50, 32, 80, 97, 121, 109, 101, 110, 116,
        32, 82, 101, 113, 117, 105, 114, 101, 100, 58];
    assert((offset is Some) == (message@.len() >= 39
        && forall |i: int| 0 <= i < 39 ==> #[trigger] message@[i] == expected[i]));
    let short: &[u8] = &[b'u'];
    assert(short@.len() == 1);
    let refused = gateway_credit_body_start(short);
    assert(refused is None);
    let exact: &[u8] = &[117, 110, 101, 120, 112, 101, 99, 116, 101, 100, 32,
        115, 116, 97, 116, 117, 115, 32, 52, 48, 50, 32, 80, 97, 121, 109, 101, 110, 116,
        32, 82, 101, 113, 117, 105, 114, 101, 100, 58];
    let accepted = gateway_credit_body_start(exact);
    assert(accepted == Some(39));
}

pub fn check_gateway_credit_decoder(bounded_json: bool) {
    use cma_sandbox_adapter::acp_credit_evidence::gateway_credit_decoder;

    let selected = gateway_credit_decoder(bounded_json);
    assert((selected is Bounded) == bounded_json);
    let bounded = gateway_credit_decoder(true);
    assert(bounded is Bounded); // checks gateway_credit_decoder_rule with acp_credit_evidence_client::check_gateway_credit_decoder in acp_credit_evidence::credit_decoder_uses_the_original_mode
    let legacy = gateway_credit_decoder(false);
    assert(legacy is Legacy);
}

pub fn check_gateway_credit_output(decision: Option<bool>) {
    use cma_sandbox_adapter::acp_credit_evidence::{gateway_credit_output, RECOVERY};

    let output = gateway_credit_output(decision);
    assert((output is Some) == (decision == Some(true)));
    assert(output is Some ==> (output->0).0@ == "insufficient_credits"@ && (output->0).1@ == RECOVERY@);
    let confirmed = gateway_credit_output(Some(true));
    let refused = gateway_credit_output(Some(false));
    let missing = gateway_credit_output(None);
    assert(confirmed is Some && (confirmed->0).0@ == "insufficient_credits"@ && (confirmed->0).1@ == RECOVERY@); // checks gateway_credit_output_rule with acp_credit_evidence_client::check_gateway_credit_output in acp_credit_evidence::credit_recovery_uses_the_original_message_and_class
    assert(refused is None && missing is None);
}

}
