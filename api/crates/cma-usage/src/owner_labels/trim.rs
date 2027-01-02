#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("trim_spec.rs");

/// Return the byte endpoints of the first and last non-whitespace scalars.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures exact_trim_bytes(text@, result)
))]
pub fn trim_bounds(text: &str) -> Option<(usize, usize)> {
    let _bytes = text.as_bytes();
    let mut chars = text.chars();
    let mut offset = 0usize;
    let mut selected = None;
    let mut _read = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            _read as int <= text@.len(),
            _read <= offset,
            vstd::std_specs::iter::IteratorSpec::decrease(&chars) is Some,
            vstd::std_specs::iter::IteratorSpec::remaining(&chars) == text@.skip(_read as int),
            _bytes@ == vstd::utf8::encode_utf8(text@),
            offset <= _bytes.len(),
            offset as int == encoded_end(text@, _read as int),
            exact_trim_bytes(text@.take(_read as int), selected),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&chars).len()
    ))]
    loop {
        match chars.next() {
            None => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! { assert(text@.take(_read as int) =~= text@); }
                return selected;
            }
            Some(c) => {
                let width = c.len_utf8();
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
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

                    next_offset(text@, _bytes@, _read as int, c, offset, width);
                }
                let end = offset + width;
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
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

                    let previous = text@.take(_read as int);
                    assert(previous.push(c) =~= text@.take(_read as int + 1));
                    trimmed_prefix_step(previous, c, selected, offset, end);
                }
                if !crate::completeness_contract::whitespace(c) {
                    let start = match selected {
                        Some((first, _)) => first,
                        None => offset,
                    };
                    selected = Some((start, end));
                }
                _read += 1;
                offset = end;
            }
        }
    }
}
