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

}
