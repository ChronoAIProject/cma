#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("successor_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LeafSource<'a> {
    pub agent: &'a str,
    pub incarnation: &'a str,
    pub last: i64,
}

// Rule — Keep the predecessor prefix only on append and fold the original rows in signed sequence order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall|sequence: i64, row: &'a Row| #[trigger] emit.requires((source.agent, source.incarnation, sequence, row)),
        emitted_leaf_answers_once(source, rows, emit),
    ensures active_certificate_successor_rule(source, prior@, rollover, rows, emit, result),
))]
pub fn successor_leaves<'a, Row>(
    source: LeafSource<'_>,
    prior: &[u8],
    rollover: bool,
    rows: &'a [Row],
    emit: impl Fn(&str, &str, i64, &'a Row) -> Vec<u8>,
) -> Option<Vec<u8>> {
    let mut leaves = Vec::new();
    if !rollover {
        leaves.extend_from_slice(prior);
    }
    let mut offset = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost mut chunks: Seq<Vec<u8>> = Seq::empty(); }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant offset <= rows.len(), chunks.len() == offset,
            forall|sequence: i64, row: &'a Row| #[trigger] emit.requires((source.agent, source.incarnation, sequence, row)),
            offset as int <= i64::MAX as int,
            source.last as int + offset as int <= i64::MAX as int,
            leaves@ == leaf_prefix(prior@, rollover) + concatenate_leaves(chunks),
            emitted_rows(source, rows, emit, chunks),
        decreases rows.len() - offset,
    ))]
    while offset < rows.len() {
        if offset as u128 >= i64::MAX as u128 {
            return None;
        }
        let sequence = source.last.checked_add(offset as i64 + 1)?;
        let mut part = emit(source.agent, source.incarnation, sequence, &rows[offset]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let previous = chunks;
            chunks = chunks.push(part);
            assert(chunks.drop_last() =~= previous);
            assert(chunks.last() == part);
            assert(concatenate_leaves(chunks) == concatenate_leaves(previous) + part@);
            assert(emitted_rows(source, rows, emit, chunks)) by {
                assert forall|i: int| 0 <= i < chunks.len() implies #[trigger]
                    emit.ensures((source.agent, source.incarnation, (source.last as int + i + 1) as i64, &rows[i]), chunks[i]) by {
                    if i < offset {
                        assert(chunks[i] == previous[i]);
                    } else {
                        assert(i == offset && chunks[i] == part);
                        assert(sequence as int == source.last as int + i + 1);
                    }
                }
            }
        }
        leaves.append(&mut part);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(leaves@ =~= leaf_prefix(prior@, rollover) + concatenate_leaves(chunks));
        }
        offset += 1;
    }
    Some(leaves)
}
