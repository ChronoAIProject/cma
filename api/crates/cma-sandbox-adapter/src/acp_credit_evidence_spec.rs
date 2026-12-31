verus! {

pub open spec fn gateway_credit_symbol_rule(error: &str, matches: bool) -> bool {
    matches == (error@ == "insufficient_credits"@)
}

pub open spec fn gateway_credit_unsigned_code_rule(code: u64, matches: bool) -> bool {
    matches == (code == 11_300u64)
}

pub open spec fn gateway_credit_signed_code_rule(code: i64, matches: bool) -> bool {
    matches == (code == 11_300i64)
}

pub open spec fn gateway_credit_field_rule(key: &str, field: GatewayCreditField) -> bool {
    &&& (field is Error <==> key@ == "error"@)
    &&& (field is Code <==> key@ == "error_code"@)
}

pub open spec fn gateway_credit_field_value_rule(field: GatewayCreditField, value: GatewayCreditValue<'_>, matches: bool) -> bool {
    match (field, value) {
        (GatewayCreditField::Error, GatewayCreditValue::Text(text)) => gateway_credit_symbol_rule(text, matches),
        (GatewayCreditField::Code, GatewayCreditValue::Unsigned(code)) => gateway_credit_unsigned_code_rule(code, matches),
        (GatewayCreditField::Code, GatewayCreditValue::Signed(code)) => gateway_credit_signed_code_rule(code, matches),
        _ => !matches,
    }
}

pub open spec fn gateway_credit_record_field_rule(
    old: (bool, bool), field: GatewayCreditField, matched: bool, new: (bool, bool),
) -> bool {
    &&& new.0 == (if field is Error { matched } else { old.0 })
    &&& new.1 == (if field is Code { matched } else { old.1 })
}

pub open spec fn gateway_credit_fields_result_rule(fields: (bool, bool), confirmed: bool) -> bool {
    confirmed == (fields.0 && fields.1)
}

pub open spec fn gateway_credit_body_bound_rule(bytes: usize, admitted: bool) -> bool {
    admitted == (bytes <= 4_194_304)
}

pub open spec fn gateway_credit_parsed_rule(parsed: Option<bool>, confirmed: bool) -> bool {
    confirmed == (parsed is Some && parsed->0)
}

pub open spec fn gateway_credit_observed_field_rule(
    fields: (bool, bool), field: GatewayCreditField, value: GatewayCreditValue<'_>, next: (bool, bool),
) -> bool {
    exists |matched: bool|
        gateway_credit_field_value_rule(field, value, matched)
            && gateway_credit_record_field_rule(fields, field, matched, next)
}

pub open spec fn gateway_credit_refusal_rule(
    error: Option<&str>, code: Option<u64>, confirmed: bool,
) -> bool {
    confirmed <==> error is Some && error->0@ == "insufficient_credits"@
        && code == Some(11_300u64)
}

pub open spec fn gateway_credit_prefix() -> Seq<u8> {
    seq![b'u', b'n', b'e', b'x', b'p', b'e', b'c', b't', b'e', b'd', b' ',
         b's', b't', b'a', b't', b'u', b's', b' ', b'4', b'0', b'2', b' ',
         b'P', b'a', b'y', b'm', b'e', b'n', b't', b' ',
         b'R', b'e', b'q', b'u', b'i', b'r', b'e', b'd', b':']
}

pub open spec fn gateway_credit_envelope_rule(message: Seq<u8>, offset: Option<usize>) -> bool {
    let prefix = gateway_credit_prefix();
    let has_prefix = message.len() >= prefix.len()
        && forall |i: int| 0 <= i < prefix.len() ==> #[trigger] message[i] == prefix[i];
    &&& (offset is Some <==> has_prefix)
    &&& (offset is Some ==> offset->0 == prefix.len())
}

pub open spec fn gateway_credit_decoder_rule(bounded_json: bool, decoder: GatewayCreditDecoder) -> bool {
    (decoder is Bounded) == bounded_json
}

pub open spec fn gateway_credit_output_rule(
    decision: Option<bool>, output: Option<(&str, &str)>,
) -> bool {
    &&& (output is Some) == (decision == Some(true))
    &&& (output is Some ==> (output->0).0@ == "insufficient_credits"@)
    &&& (output is Some ==> (output->0).1@ == RECOVERY@)
}

}
