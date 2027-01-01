//! Decide what a complete list of stored Agents is.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("agent_rules_spec.rs");

/// Rule — A list holds every row in its order, or the first row that cannot be read refuses all of them.
#[cfg_attr(verus_keep_ghost, verus_spec(decoded =>
    requires forall|row: &D| decode.requires((row,)), single_result(decode),
    ensures decoded_rows_rule(rows@, decode, decoded)
))]
pub fn decoded_rows<D, A, E>(rows: &[D], decode: impl Fn(&D) -> Result<A, E>) -> Result<Vec<A>, E> {
    let mut items = Vec::new();
    let mut next = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            next <= rows@.len(), items@.len() == next,
            forall|row: &D| decode.requires((row,)),
            forall|i: int| #![trigger rows@[i]] #![trigger items@[i]] 0 <= i < next ==> decode.ensures((&rows@[i],), Ok(items@[i])),
        decreases rows@.len() - next
    ))]
    while next < rows.len() {
        match decode(&rows[next]) {
            Ok(item) => items.push(item),
            Err(error) => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(decode.ensures((&rows@[next as int],), Err(error)));
                    assert forall|i: int| 0 <= i < next implies #[trigger] row_is_read(rows@[i], decode) by {
                        assert(decode.ensures((&rows@[i],), Ok(items@[i])));
                    }
                }
                return Err(error);
            }
        }
        next += 1;
    }
    Ok(items)
}
