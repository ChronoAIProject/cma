use cma_sandbox_adapter::acp_credit_evidence::{
    gateway_credit_body_start, gateway_credit_refused, gateway_credit_signed_code,
    gateway_credit_symbol, gateway_credit_unsigned_code,
};

#[test]
fn streamed_credit_symbol_requires_exact_case() {
    assert!(gateway_credit_symbol("insufficient_credits"));
    assert!(!gateway_credit_symbol("Insufficient_credits"));
    assert!(!gateway_credit_symbol("insufficient_credits "));
}

#[test]
fn streamed_unsigned_credit_code_keeps_the_exact_value() {
    assert!(gateway_credit_unsigned_code(11_300));
    assert!(!gateway_credit_unsigned_code(11_299));
    assert!(!gateway_credit_unsigned_code(11_301));
    assert!(!gateway_credit_unsigned_code(u64::MAX));
}

#[test]
fn streamed_signed_credit_code_rejects_the_negative() {
    assert!(gateway_credit_signed_code(11_300));
    assert!(!gateway_credit_signed_code(-11_300));
    assert!(!gateway_credit_signed_code(i64::MIN));
}

#[test]
fn streaming_credit_fields_replace_only_the_named_value() {
    use cma_sandbox_adapter::acp_credit_evidence::*;
    use GatewayCreditField::{Code, Error, Other};
    use GatewayCreditValue::{Signed, Text, Unsigned};

    assert!(matches!(gateway_credit_field("error"), Error));
    assert!(matches!(gateway_credit_field("error_code"), Code));
    assert!(matches!(gateway_credit_field("Error"), Other));
    assert!(gateway_credit_field_matches(
        Error,
        Text("insufficient_credits")
    ));
    assert!(gateway_credit_field_matches(Code, Signed(11_300)));
    assert!(!gateway_credit_field_matches(Error, Unsigned(11_300)));
    assert!(!gateway_credit_field_matches(Code, Text("11300")));
    assert!(!gateway_credit_field_matches(Code, Signed(-11_300)));

    assert_eq!(
        gateway_credit_record_field((true, true), Code, false),
        (true, false)
    );
    assert_eq!(
        gateway_credit_record_field((true, true), Error, false),
        (false, true)
    );
    assert_eq!(
        gateway_credit_record_field((false, true), Other, true),
        (false, true)
    );
    assert!(gateway_credit_fields_match((true, true)));
    assert!(!gateway_credit_fields_match((true, false)));
    assert!(gateway_credit_body_within_bound(4_194_304));
    assert!(!gateway_credit_body_within_bound(4_194_305));
}

#[test]
fn streaming_credit_requires_confirmed_parsed_discriminators() {
    use cma_sandbox_adapter::acp_credit_evidence::gateway_credit_parsed;
    use cma_sandbox_adapter::credit_error_json::matches;

    assert!(!gateway_credit_parsed(None));
    assert!(!gateway_credit_parsed(Some(false)));
    assert!(gateway_credit_parsed(Some(true)));
    assert!(!matches(
        r#"{"error":"insufficient_credits","error_code":11300"#
    ));
    assert!(!matches(
        r#"{"error":"insufficient_credits","error_code":11301}"#
    ));
    assert!(matches(
        r#"{"error":"insufficient_credits","error_code":11300} transport detail"#
    ));
}

#[test]
fn streaming_credit_uses_the_actual_occurrence() {
    use cma_sandbox_adapter::acp_credit_evidence::{
        gateway_credit_record_observed, GatewayCreditField as Field, GatewayCreditValue as Value,
    };
    use cma_sandbox_adapter::credit_error_json::matches;

    assert_eq!(
        gateway_credit_record_observed((true, true), Field::Code, Value::Text("11300")),
        (true, false)
    );
    assert_eq!(
        gateway_credit_record_observed((true, false), Field::Code, Value::Unsigned(11_300)),
        (true, true)
    );
    assert!(!matches(
        r#"{"error":"insufficient_credits","error_code":11300,"error_code":null}"#
    ));
    assert!(matches(
        r#"{"error":"insufficient_credits","error_code":null,"error_code":11300}"#
    ));
}

#[test]
fn credit_refusal_requires_both_exact_gateway_fields() {
    let tag = Some("insufficient_credits");
    assert!(gateway_credit_refused(tag, Some(11_300)));
    assert!(!gateway_credit_refused(tag, Some(11_301)));
    assert!(!gateway_credit_refused(tag, None));
    assert!(!gateway_credit_refused(None, Some(11_300)));
    assert!(!gateway_credit_refused(
        Some("Insufficient_credits"),
        Some(11_300)
    ));
    assert!(!gateway_credit_refused(
        Some("payment_required"),
        Some(11_300)
    ));
}

#[test]
fn credit_envelope_returns_its_exact_ascii_suffix_offset() {
    let message = b"unexpected status 402 Payment Required: {} arbitrary body";
    assert_eq!(gateway_credit_body_start(message), Some(39));
    assert_eq!(&message[39..], b" {} arbitrary body");
    assert_eq!(
        gateway_credit_body_start(b"unexpected status 402 Payment Required"),
        None
    );
    assert_eq!(
        gateway_credit_body_start(b"unexpected status 402 payment required: {}"),
        None
    );
}

#[test]
fn credit_decoder_uses_the_original_mode() {
    use cma_sandbox_adapter::acp_credit_evidence::{gateway_credit_decoder, GatewayCreditDecoder};

    assert_eq!(gateway_credit_decoder(true), GatewayCreditDecoder::Bounded);
    assert_eq!(gateway_credit_decoder(false), GatewayCreditDecoder::Legacy);
}

#[test]
fn credit_recovery_uses_the_original_message_and_class() {
    use cma_sandbox_adapter::acp_credit_failure::classify;

    let message = r#"unexpected status 402 Payment Required: {"error":"insufficient_credits","error_code":11300}"#;
    let recovery = "The Agent turn ended because the model billing account has insufficient credits (HTTP 402). Earlier work may have produced results. Review the conversation and ask the Sandbox owner to confirm and top up the account used for model requests. Then send a new message to continue. This failed turn will not be replayed automatically. Repeating a task may repeat effects that already occurred.";
    let diagnostic = format!("\u{2003}{} transport detail", message.replace(": {", ":\u{2003}{"));
    for bounded in [false, true] {
        assert_eq!(classify(&diagnostic, bounded), Some(("insufficient_credits", recovery)));
        assert_eq!(classify(&message.replace("11300", "11301"), bounded), None);
        assert_eq!(classify(&message.replace("Payment", "payment"), bounded), None);
    }
    let oversized = format!("{message}{}", " ".repeat(4 * 1024 * 1024));
    assert_eq!(classify(&oversized, false), Some(("insufficient_credits", recovery)));
    assert_eq!(classify(&oversized, true), None);
}
