#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("equality_spec.rs");

/// One ordered field borrowed from a stored preparation record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Field<'a> {
    Text(&'a str),
    OptionalText(Option<&'a str>),
    Number(u64),
    OptionalNumber(Option<u64>),
    Flag(bool),
    OptionalFlag(Option<bool>),
    Length(usize),
    Tag(u8),
}

// Rule — Compare the field kind and its original value, including optional presence.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures prepared_field_equality_rule(left, right, equal)))]
pub fn same_field(left: &Field<'_>, right: &Field<'_>) -> bool {
    match (left, right) {
        (Field::Text(left), Field::Text(right)) => *left == *right,
        (Field::OptionalText(None), Field::OptionalText(None)) => true,
        (Field::OptionalText(Some(left)), Field::OptionalText(Some(right))) => *left == *right,
        (Field::Number(left), Field::Number(right)) => *left == *right,
        (Field::OptionalNumber(left), Field::OptionalNumber(right)) => *left == *right,
        (Field::Flag(left), Field::Flag(right)) => *left == *right,
        (Field::OptionalFlag(left), Field::OptionalFlag(right)) => *left == *right,
        (Field::Length(left), Field::Length(right)) => *left == *right,
        (Field::Tag(left), Field::Tag(right)) => *left == *right,
        _ => false,
    }
}

// Rule — Require equal lengths and equality at each original position.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures prepared_fields_equality_rule(left, right, equal)))]
pub fn same_fields(left: &[Field<'_>], right: &[Field<'_>]) -> bool {
    if left.len() != right.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(field_values(left@).len() == left@.len());
            assert(field_values(right@).len() == right@.len());
        }
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant left.len() == right.len(), index <= left.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] prepared_field_matches(&left@[i], &right@[i]),
        decreases left.len() - index,
    ))]
    while index < left.len() {
        if !same_field(&left[index], &right[index]) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(field_values(left@)[index as int] != field_values(right@)[index as int]);
            }
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall|i: int| 0 <= i < field_values(left@).len() implies
            field_values(left@)[i] == field_values(right@)[i] by {
            assert(prepared_field_matches(&left@[i], &right@[i]));
            assert(field_values(left@)[i] == prepared_field_value(&left@[i]));
            assert(field_values(right@)[i] == prepared_field_value(&right@[i]));
        }
        assert(field_values(left@) =~= field_values(right@));
    }
    true
}
