use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::{encode_utf8, encode_utf8_valid_utf8, is_char_boundary, is_char_boundary_start_end_of_seq, valid_utf8};

verus! {

pub open spec fn maximal_prefix_length(value: &str, limit: usize, length: int) -> bool {
    &&& 0 <= length <= limit && length <= value.spec_bytes().len()
    &&& is_char_boundary(value.spec_bytes(), length)
    &&& forall|i: int| length < i <= limit && i <= value.spec_bytes().len() ==>
        !#[trigger] is_char_boundary(value.spec_bytes(), i)
}

pub open spec fn bounded_prefix_rule(value: &str, limit: usize, prefix: Seq<char>) -> bool {
    let bytes = encode_utf8(prefix);
    maximal_prefix_length(value, limit, bytes.len() as int)
        && bytes =~= value.spec_bytes().take(bytes.len() as int)
}

pub open spec fn bounded_prefix_copy_rule(value: &str, limit: usize, prefix: Seq<char>) -> bool {
    bounded_prefix_rule(value, limit, prefix)
}

pub open spec fn appended_bounded_text(
    before: &String, value: &str, limit: usize, after: &String,
) -> bool {
    let used = encode_utf8(before@).len();
    if used >= limit {
        after@ == before@
    } else {
        exists|prefix: Seq<char>| #[trigger] bounded_prefix_rule(value, (limit - used) as usize, prefix)
            && after@ =~= before@ + prefix
    }
}

}
