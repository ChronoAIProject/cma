use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn valid_model_rule(model: &str, overhead: u64, trimmed: bool, result: Result<(), BudgetError>) -> bool {
    if trimmed && model.spec_bytes().len() <= 128 && 1 <= overhead <= 1_048_576 {
        result == Ok(())
    } else {
        result == Err(BudgetError::InvalidPolicy)
    }
}

pub open spec fn hexadecimal(byte: u8) -> bool {
    (b'0' <= byte <= b'9') || (b'A' <= byte <= b'F') || (b'a' <= byte <= b'f')
}

pub open spec fn fingerprint_rule(bytes: Seq<u8>, result: bool) -> bool {
    result <==> bytes.len() == 64 && forall|i: int| 0 <= i < 64 ==> hexadecimal(#[trigger] bytes[i])
}

pub open spec fn request_quote_rule(
    model: &RequestModelPolicy, policy: &BudgetPolicy, requested: &str, input_bytes: u64, max_output_tokens: u64, fingerprint: &str, result: Result<u64, BudgetError>,
) -> bool {
    let input = input_bytes as int + model.input_overhead_tokens;
    if requested@ == model.model@ && 1 <= input_bytes <= 32_768
        && 1 <= max_output_tokens <= 4096
        && fingerprint_rule(fingerprint.spec_bytes(), true) && input <= u64::MAX
    {
        super::value_usage_rule(policy, input as u64, max_output_tokens, result)
    } else {
        result == Err(BudgetError::Unavailable)
    }
}

pub open spec fn requested_model_admission_rule(
    name: Seq<char>, overhead: u64, result: Result<(), BudgetError>,
) -> bool {
    let allowed = vstd::utf8::encode_utf8(name).len() <= 128
        && name.len() > 0
        && !name[0].is_whitespace()
        && !name.last().is_whitespace()
        && 1 <= overhead <= 1_048_576;
    result == if allowed { Ok(()) } else { Err(BudgetError::InvalidPolicy) }
}

}
