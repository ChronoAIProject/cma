use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::{encode_utf8_valid_utf8, is_char_boundary, valid_utf8};

verus! {

pub open spec fn live_fragment_suffix_rule(value: &str, start: usize, suffix: Option<&str>) -> bool {
    let bytes = value.spec_bytes();
    let boundary = start <= bytes.len() && is_char_boundary(bytes, start as int);
    match suffix {
        Some(text) => boundary && text.spec_bytes() =~= bytes.skip(start as int),
        None => !boundary,
    }
}

}
