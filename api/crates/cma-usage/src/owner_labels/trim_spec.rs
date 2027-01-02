verus! {
use crate::completeness_contract::unicode_whitespace;
use vstd::utf8::{encode_scalar, encode_utf8};

pub open spec fn encoded_end(text: Seq<char>, index: int) -> int {
    encode_utf8(text.take(index)).len() as int
}

pub open spec fn exact_trim_bytes(text: Seq<char>, result: Option<(usize, usize)>) -> bool {
    match result {
        None => forall |i: int| 0 <= i < text.len() ==> unicode_whitespace(#[trigger] text[i]),
        Some((start, end)) => {
            &&& start < end <= encode_utf8(text).len()
            &&& exists |edges: (int, int)|
                #[trigger] trim_edges(text, edges.0, edges.1)
                    && start as int == encoded_end(text, edges.0)
                    && end as int == encoded_end(text, edges.1 + 1)
        },
    }
}

pub open spec fn trim_edges(text: Seq<char>, first: int, last: int) -> bool {
    &&& 0 <= first <= last < text.len()
    &&& !unicode_whitespace(text[first])
    &&& !unicode_whitespace(text[last])
    &&& forall |i: int| 0 <= i < first || last < i < text.len()
        ==> unicode_whitespace(#[trigger] text[i])
}
}
