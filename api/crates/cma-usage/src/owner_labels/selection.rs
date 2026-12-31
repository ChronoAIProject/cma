#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("selection_spec.rs");

use super::{rules::public_label_bytes, trim::trim_bounds};

/// Select the original bytes a public label may expose.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures owner_label_selection(subject@, name, result)
))]
pub fn select_public_label(subject: &str, name: Option<&str>) -> Option<(usize, usize)> {
    let Some(name) = name else {
        return None;
    };
    let bounds = trim_bounds(name);
    let Some((start, end)) = bounds else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { reject_label(subject@, name, bounds); }
        return None;
    };
    let bytes = name.as_bytes();
    let selected = &bytes[start..end];
    if public_label_bytes(selected, subject.as_bytes()) {
        Some((start, end))
    } else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { reject_label(subject@, name, bounds); }
        None
    }
}

/// Borrow the exact accepted label from the original directory value.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures public_name_rule(subject@, name, result)
))]
pub fn public_name<'a>(subject: &str, name: Option<&'a str>) -> Option<&'a str> {
    let (Some(name), Some((start, end))) = (name, select_public_label(subject, name)) else {
        return None;
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        super::trim::trimmed_utf8_boundaries(name@, start, end);
    }
    let (through_end, _) = name.split_at(end);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let bytes = name.spec_bytes();
        vstd::utf8::encode_utf8_valid_utf8(name@);
        vstd::utf8::lemma_is_char_boundary_prefix(bytes, start as int, end as int);
        assert(through_end.spec_bytes() =~= bytes.take(end as int));
    }
    let (_, label) = through_end.split_at(start);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(publishable_label(subject@, name, start, end));
        let source_bytes = name.spec_bytes();
        let chosen_bytes = source_bytes.subrange(start as int, end as int);
        assert(through_end.spec_bytes().skip(start as int) =~= chosen_bytes);
        assert(label.spec_bytes() =~= chosen_bytes);
        assert(exists |bounds: (usize, usize)|
            #[trigger] publishable_label(subject@, name, bounds.0, bounds.1)
                && label.spec_bytes() == name.spec_bytes().subrange(bounds.0 as int, bounds.1 as int)) by {
            let chosen = (start, end);
            assert(publishable_label(subject@, name, chosen.0, chosen.1));
        };
    }
    Some(label)
}

/// Empty pages do not acquire a directory read.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures owner_name_lookup_rule(count, result)
))]
pub fn owner_name_lookup_needed(count: usize) -> bool {
    count != 0
}
