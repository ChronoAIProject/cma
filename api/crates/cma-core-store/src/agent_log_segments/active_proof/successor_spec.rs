verus! {

pub open spec fn leaf_prefix(prior: Seq<u8>, rollover: bool) -> Seq<u8> {
    if rollover { Seq::empty() } else { prior }
}

pub open spec fn concatenate_leaves(parts: Seq<Vec<u8>>) -> Seq<u8>
    decreases parts.len(),
{
    if parts.len() == 0 {
        Seq::empty()
    } else {
        concatenate_leaves(parts.drop_last()) + parts.last()@
    }
}

#[verifier::prophetic]
pub open spec fn emitted_rows<'a, Row, Emit: Fn(&str, &str, i64, &'a Row) -> Vec<u8>>(
    source: LeafSource<'_>, rows: &'a [Row], emit: Emit, parts: Seq<Vec<u8>>,
) -> bool {
    forall|index: int| 0 <= index < parts.len() ==> #[trigger]
        emit.ensures((source.agent, source.incarnation, (source.last as int + index + 1) as i64, &rows[index]), parts[index])
}

// Each row whose position can be stored is encoded to one leaf.
#[verifier::prophetic]
pub open spec fn emitted_leaf_answers_once<'a, Row, Emit: Fn(&str, &str, i64, &'a Row) -> Vec<u8>>(
    source: LeafSource<'_>, rows: &'a [Row], emit: Emit,
) -> bool {
    forall|index: int, one: Vec<u8>, other: Vec<u8>| 0 <= index < rows@.len()
        && source.last as int + index + 1 <= i64::MAX as int
        && #[trigger] emit.ensures((source.agent, source.incarnation, (source.last as int + index + 1) as i64, &rows[index]), one)
        && #[trigger] emit.ensures((source.agent, source.incarnation, (source.last as int + index + 1) as i64, &rows[index]), other)
        ==> one@ =~= other@
}

#[verifier::prophetic]
pub open spec fn active_certificate_successor_rule<'a, Row, Emit: Fn(&str, &str, i64, &'a Row) -> Vec<u8>>(
    source: LeafSource<'_>, prior: Seq<u8>, rollover: bool, rows: &'a [Row], emit: Emit, result: Option<Vec<u8>>,
) -> bool {
    let count = rows@.len();
    let fits = count <= i64::MAX as int && source.last as int + count <= i64::MAX as int;
    match result {
        None => !fits,
        Some(leaves) => fits && exists|parts: Seq<Vec<u8>>| parts.len() == count
            && emitted_rows(source, rows, emit, parts)
            && leaves@ == leaf_prefix(prior, rollover) + #[trigger] concatenate_leaves(parts),
    }
}

}
