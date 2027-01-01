use crate::usage_outbox_rules::{decimal_prefix, outbox_decimal_rule};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn nyxid_cursor_page_rule(
    validated: u64, head: Option<&str>, next_page_bytes: Option<usize>, allowed: bool,
) -> bool {
    allowed == ((head.is_some() == (validated > 0))
        && (next_page_bytes matches Some(bytes) ==> 1 <= bytes <= 4096))
}


pub open spec fn nyxid_page_input_rule(
    validated: &str, head: Option<&str>, token: Option<&str>, result: Result<(), TransportError>,
) -> bool {
    let bytes = validated.spec_bytes();
    let canonical = !outbox_decimal_rule(bytes, None);
    let head_matches = head.is_some() == (decimal_prefix(bytes) > 0);
    let token_fits = token matches Some(text) ==> 1 <= text.spec_bytes().len() <= 4096;
    result == if canonical && head_matches && token_fits { Ok(()) } else { Err(TransportError::Invalid) }
}

pub open spec fn nyxid_decode_rule<T, E>(decoded: Result<T, E>, result: Result<T, TransportError>) -> bool {
    match decoded {
        Ok(value) => result == Ok(value),
        Err(_) => result == Err(TransportError::Invalid),
    }
}

pub open spec fn nyxid_missing_range_rule(first: String, last: String, range: &MissingRange) -> bool {
    range.from@ == first@ && range.through@ == last@
}

}
