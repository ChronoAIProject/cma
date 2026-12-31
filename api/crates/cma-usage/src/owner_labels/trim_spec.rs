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

pub proof fn trim_result_is_unique(
    text: Seq<char>, a: Option<(usize, usize)>, b: Option<(usize, usize)>,
)
    requires exact_trim_bytes(text, a), exact_trim_bytes(text, b),
    ensures a == b,
{
    match (a, b) {
        (Some((a_start, a_end)), Some((b_start, b_end))) => {
            let x = choose |edges: (int, int)| #[trigger] trim_edges(text, edges.0, edges.1)
                && a_start as int == encoded_end(text, edges.0)
                && a_end as int == encoded_end(text, edges.1 + 1);
            let y = choose |edges: (int, int)| #[trigger] trim_edges(text, edges.0, edges.1)
                && b_start as int == encoded_end(text, edges.0)
                && b_end as int == encoded_end(text, edges.1 + 1);
            if x.0 != y.0 {
                let first = if x.0 < y.0 { x.0 } else { y.0 };
                assert(unicode_whitespace(text[first]));
                assert(!unicode_whitespace(text[first]));
            }
            if x.1 != y.1 {
                let last = if x.1 > y.1 { x.1 } else { y.1 };
                assert(unicode_whitespace(text[last]));
                assert(!unicode_whitespace(text[last]));
            }
        },
        (Some((start, end)), None) | (None, Some((start, end))) => {
            let record = choose |edges: (int, int)| #[trigger] trim_edges(text, edges.0, edges.1)
                && start as int == encoded_end(text, edges.0)
                && end as int == encoded_end(text, edges.1 + 1);
            assert(unicode_whitespace(text[record.0]));
            assert(!unicode_whitespace(text[record.0]));
        },
        (None, None) => (),
    }
}

pub proof fn trimmed_utf8_boundaries(text: Seq<char>, start: usize, end: usize)
    requires exact_trim_bytes(text, Some((start, end))),
    ensures
        vstd::utf8::is_char_boundary(encode_utf8(text), start as int),
        vstd::utf8::is_char_boundary(encode_utf8(text), end as int),
{
    let edges = choose |edges: (int, int)| #[trigger] trim_edges(text, edges.0, edges.1)
        && start as int == encoded_end(text, edges.0)
        && end as int == encoded_end(text, edges.1 + 1);
    prefix_is_boundary(text, edges.0);
    prefix_is_boundary(text, edges.1 + 1);
}

proof fn prefix_is_boundary(text: Seq<char>, index: int)
    requires 0 <= index <= text.len(),
    ensures vstd::utf8::is_char_boundary(encode_utf8(text), encoded_end(text, index)),
{
    let prefix = text.take(index);
    let suffix = text.skip(index);
    let bytes = encode_utf8(text);
    let first = encode_utf8(prefix);
    let last = encode_utf8(suffix);
    assert(prefix + suffix =~= text);
    vstd::utf8::encode_utf8_concat(prefix, suffix);
    vstd::utf8::encode_utf8_valid_utf8(text);
    if last.len() == 0 {
        assert(first.len() == bytes.len());
        vstd::utf8::is_char_boundary_start_end_of_seq(bytes);
    } else {
        vstd::utf8::encode_utf8_valid_utf8(suffix);
        vstd::utf8::is_char_boundary_start_end_of_seq(last);
        vstd::utf8::is_char_boundary_iff_not_is_continuation_byte(last, 0);
        assert(bytes[first.len() as int] == last[0]);
        vstd::utf8::is_char_boundary_iff_not_is_continuation_byte(bytes, first.len() as int);
    }
}

pub open spec fn trim_edges(text: Seq<char>, first: int, last: int) -> bool {
    &&& 0 <= first <= last < text.len()
    &&& !unicode_whitespace(text[first])
    &&& !unicode_whitespace(text[last])
    &&& forall |i: int| 0 <= i < first || last < i < text.len()
        ==> unicode_whitespace(#[trigger] text[i])
}

proof fn trimmed_prefix_step(
    text: Seq<char>, next: char, before: Option<(usize, usize)>, offset: usize, end: usize,
)
    requires
        exact_trim_bytes(text, before),
        offset as int == encode_utf8(text).len(),
        end as int == encode_utf8(text.push(next)).len(),
    ensures
        exact_trim_bytes(text.push(next),
            if unicode_whitespace(next) { before } else {
                Some((match before { Some((start, _)) => start, None => offset }, end))
            }),
{
    let extended = text.push(next);
    let pos = text.len() as int;
    assert(extended.take(pos) =~= text);
    assert(extended.take(pos + 1) =~= extended);
    vstd::utf8::lemma_encode_utf8_len_strictly_monotonic(extended, pos, pos + 1);
    assert(offset < end);
    match before {
        None => {
            if unicode_whitespace(next) {
                assert forall |i: int| 0 <= i < extended.len()
                    implies unicode_whitespace(#[trigger] extended[i]) by {
                    if i < pos { assert(extended[i] == text[i]); }
                };
                assert(exact_trim_bytes(extended, None));
            } else {
                assert forall |i: int| 0 <= i < pos
                    implies unicode_whitespace(#[trigger] extended[i]) by {
                    assert(extended[i] == text[i]);
                };
                assert(trim_edges(extended, pos, pos));
                assert(encoded_end(extended, pos) == offset);
                assert(encoded_end(extended, pos + 1) == end);
                assert(exists |edges: (int, int)| #[trigger] trim_edges(extended, edges.0, edges.1)
                    && offset as int == encoded_end(extended, edges.0)
                    && end as int == encoded_end(extended, edges.1 + 1)) by {
                    assert(trim_edges(extended, (pos, pos).0, (pos, pos).1));
                };
                assert(exact_trim_bytes(extended, Some((offset, end))));
            }
        }
        Some((start, previous_end)) => {
            let pair = choose |edges: (int, int)|
                #[trigger] trim_edges(text, edges.0, edges.1)
                    && start as int == encoded_end(text, edges.0)
                    && previous_end as int == encoded_end(text, edges.1 + 1);
            let (first, old_last) = pair;
            let last = if unicode_whitespace(next) { old_last } else { pos };
            assert(extended.take(first) =~= text.take(first));
            assert(extended.take(old_last + 1) =~= text.take(old_last + 1));
            assert forall |i: int| 0 <= i < first || last < i < extended.len()
                implies unicode_whitespace(#[trigger] extended[i]) by {
                if i < pos { assert(extended[i] == text[i]); }
            };
            assert(trim_edges(extended, first, last));
            assert(encoded_end(extended, first) == start);
            if unicode_whitespace(next) {
                assert(encoded_end(extended, last + 1) == previous_end);
                assert(exact_trim_bytes(extended, before));
            } else {
                assert(encoded_end(extended, last + 1) == end);
                assert(start <= offset) by {
                    assert(first < pos);
                    vstd::utf8::lemma_encode_utf8_len_strictly_monotonic(extended, first, pos);
                };
                assert(exists |edges: (int, int)| #[trigger] trim_edges(extended, edges.0, edges.1)
                    && start as int == encoded_end(extended, edges.0)
                    && end as int == encoded_end(extended, edges.1 + 1)) by {
                    assert(trim_edges(extended, (first, last).0, (first, last).1));
                };
                assert(exact_trim_bytes(extended, Some((start, end))));
            }
        }
    }
}

proof fn next_offset(text: Seq<char>, bytes: Seq<u8>, position: int, ch: char, offset: usize, width: usize)
    requires
        0 <= position < text.len(), ch == text[position],
        bytes == encode_utf8(text), bytes.len() <= usize::MAX,
        offset as int == encoded_end(text, position),
        width as int == encode_scalar(ch as u32).len(),
    ensures
        offset + width <= bytes.len(),
        offset + width == encoded_end(text, position + 1),
{
    let prefix = text.take(position);
    assert(prefix.push(ch) =~= text.take(position + 1));
    vstd::utf8::encode_utf8_push(prefix, ch);
    if position + 1 < text.len() {
        vstd::utf8::lemma_encode_utf8_len_strictly_monotonic(text, position + 1, text.len() as int);
    }
    assert(text.take(text.len() as int) =~= text);
}
}
