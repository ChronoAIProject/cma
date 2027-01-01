use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::{
    encode_utf8, encode_utf8_concat, encode_utf8_valid_utf8, is_char_boundary,
    is_char_boundary_start_end_of_seq,
};

verus! {

pub open spec fn display_name_rule(agent_name: &str, suffix: &str, result: String) -> bool {
    let source = agent_name.spec_bytes();
    let tail = suffix.spec_bytes();
    let output = encode_utf8(result@);
    let end = output.len() - tail.len();
    &&& output.len() <= 80
    &&& 0 <= end <= source.len()
    &&& output == source.take(end) + tail
    &&& is_char_boundary(source, end)
    &&& forall |i: int| end < i <= source.len() && i + tail.len() <= 80
        ==> !is_char_boundary(source, i)
    &&& source.len() + tail.len() <= 80 ==> end == source.len()
}

}
