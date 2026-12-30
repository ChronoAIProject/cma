use vstd::prelude::{proof, proof_decl};
use vstd::std_specs::iter::IteratorSpec;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::{encode_scalar, encode_utf8, encode_utf8_push};

verus! {

pub open spec fn utf8_byte_count(value: &str, length: usize) -> bool {
    length == encode_utf8(value@).len()
}


pub open spec fn has_non_whitespace(text: Seq<char>) -> bool {
    exists |i: int| 0 <= i < text.len() && !(#[trigger] text[i]).is_whitespace()
}

pub open spec fn no_edge_whitespace(text: Seq<char>) -> bool {
    text.len() == 0 || (!text[0].is_whitespace() && !text.last().is_whitespace())
}

pub open spec fn control(scalar: char) -> bool {
    (scalar as u32) < 32 || 127 <= (scalar as u32) < 160
}

pub open spec fn has_control(text: Seq<char>) -> bool {
    exists |i: int| 0 <= i < text.len() && control(#[trigger] text[i])
}

pub open spec fn spaces(s:Seq<char>, low:int, high:int) -> bool {
    forall|i:int| low <= i < high ==> (#[trigger] s[i]).is_whitespace()
}
pub open spec fn trim_range(s:Seq<char>, l:int, h:int)->bool {
    &&& 0 <= l <= h <= s.len()
    &&& spaces(s,0,l) && spaces(s,h,s.len() as int)
    &&& l == h || (!s[l].is_whitespace() && !s[h-1].is_whitespace())
}

pub open spec fn trimmed_length(value: &str, length: usize) -> bool {
    &&& length <= value.spec_bytes().len()
    &&& (length == value.spec_bytes().len()) == no_edge_whitespace(value@)
    &&& exists |low: int, high: int| #[trigger] trim_range(value@, low, high)
        && length == encode_utf8(value@.subrange(low, high)).len()
}

}
