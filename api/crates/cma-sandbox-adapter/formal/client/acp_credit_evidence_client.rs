use cma_sandbox_adapter::acp_credit_evidence::{
    gateway_credit_signed_code, gateway_credit_symbol, gateway_credit_unsigned_code,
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

}
