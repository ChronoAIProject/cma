verus! {
use crate::completeness_contract::unicode_whitespace;
use super::{
    rules::public_label_rule,
    trim::{encoded_end, exact_trim_bytes, trim_edges},
};
use vstd::{string::StringSliceAdditionalSpecFns, utf8::encode_utf8};

pub open spec fn publishable_label(
    subject: Seq<char>, name: &str, start: usize, end: usize,
) -> bool {
    &&& exact_trim_bytes(name@, Some((start, end)))
    &&& public_label_rule(name.spec_bytes().subrange(start as int, end as int), encode_utf8(subject))
}

pub open spec fn owner_label_selection(
    subject: Seq<char>, name: Option<&str>, selected: Option<(usize, usize)>,
) -> bool {
    match (name, selected) {
        (None, None) => true,
        (Some(name), Some((start, end))) => publishable_label(subject, name, start, end),
        (Some(name), None) => forall |start: usize, end: usize|
            !#[trigger] publishable_label(subject, name, start, end),
        _ => false,
    }
}

pub open spec fn public_name_rule(
    subject: Seq<char>, source: Option<&str>, result: Option<&str>,
) -> bool {
    match (source, result) {
        (None, None) => true,
        (Some(name), Some(label)) => exists |bounds: (usize, usize)|
            #[trigger] publishable_label(subject, name, bounds.0, bounds.1)
                && label.spec_bytes() == name.spec_bytes().subrange(bounds.0 as int, bounds.1 as int),
        (Some(name), None) => owner_label_selection(subject, Some(name), None),
        _ => false,
    }
}

pub open spec fn owner_name_lookup_rule(count: usize, needed: bool) -> bool {
    needed <==> count > 0
}
}
