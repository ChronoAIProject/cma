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
                ::vstd::prelude::proof! { next_offset(text@, _bytes@, _read as int, c, offset, width); }
                let end = offset + width;
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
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
