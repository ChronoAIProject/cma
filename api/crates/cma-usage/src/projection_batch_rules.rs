//! Identity and encoded-byte accounting for chart projections.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("projection_batch_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PROJECTION_KIND_FIELD: &str = "kind";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IdentityField {
    Text(&'static str),
    Int64(&'static str),
    Kind(&'static str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projection_identity_rule(kind, result.0, result.1@)))]
pub fn projection_identity(kind: &str) -> (&'static str, [IdentityField; 6]) {
    let prefix = if kind == "contributor" { "z" } else { "p" };
    (
        prefix,
        [
            IdentityField::Text("report_id"),
            IdentityField::Int64("generation"),
            IdentityField::Kind(PROJECTION_KIND_FIELD),
            IdentityField::Int64("metric"),
            IdentityField::Text("series"),
            IdentityField::Int64("chunk"),
        ],
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProjectionRow<T> {
    pub encoded_bytes: usize,
    pub row: T,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projection_push_rule(
    *old(remaining), *final(remaining), old(rows)@, final(rows)@, incoming, exhausted, result,
)))]
pub fn push_projection_row<T, E>(
    remaining: &mut usize,
    rows: &mut Vec<ProjectionRow<T>>,
    incoming: ProjectionRow<T>,
    exhausted: E,
) -> Result<(), E> {
    let Some(bytes_left) = remaining.checked_sub(incoming.encoded_bytes) else {
        return Err(exhausted);
    };
    *remaining = bytes_left;
    rows.push(incoming);
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projection_append_rule(
    *old(remaining), *final(remaining), old(rows)@, final(rows)@, incoming@, exhausted, result,
)))]
pub fn append_projection_rows<T, E>(
    remaining: &mut usize,
    rows: &mut Vec<ProjectionRow<T>>,
    mut incoming: Vec<ProjectionRow<T>>,
    exhausted: E,
) -> Result<(), E> {
    let mut bytes_left = Some(*remaining);
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= incoming.len(),
            projection_byte_balance(*remaining, projection_row_bytes(incoming@.take(index as int)), bytes_left),
        decreases incoming.len() - index,
    ))]
    while index < incoming.len() {
        let bytes = incoming[index].encoded_bytes;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = incoming@.take(index as int + 1);
            assert(prefix.drop_last() =~= incoming@.take(index as int));
            assert(prefix.last() == incoming@[index as int]);
            assert(projection_row_bytes(prefix) ==
                projection_row_bytes(incoming@.take(index as int)) + bytes as nat) by {
                reveal_with_fuel(projection_row_bytes, 2);
            };
        }
        bytes_left = match bytes_left {
            Some(left) => left.checked_sub(bytes),
            None => None,
        };
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(incoming@.take(index as int) =~= incoming@); }
    let Some(bytes_left) = bytes_left else {
        return Err(exhausted);
    };
    *remaining = bytes_left;
    rows.append(&mut incoming);
    Ok(())
}
