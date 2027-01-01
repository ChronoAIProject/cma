verus! {

pub open spec fn connection_visit_batch_rule<T>(
    rows: Seq<(bool, T)>, migration: bool, size: usize,
) -> bool {
    if rows.len() == 0 {
        size == 0
    } else if migration || !rows[0].0 {
        size == 1
    } else {
        &&& 0 < size <= rows.len()
        &&& size <= 32
        &&& forall|i: int| 0 <= i < size ==> rows[i].0
        &&& size == rows.len() || size == 32 || !rows[size as int].0
    }
}


pub open spec fn connection_visit_dispatch_rule<T>(
    rows: Seq<(bool, T)>, migration: bool, dispatch: ConnectionVisitDispatch,
) -> bool {
    match dispatch {
        ConnectionVisitDispatch::Empty => rows.len() == 0,
        ConnectionVisitDispatch::Single => connection_visit_batch_rule(rows, migration, 1),
        ConnectionVisitDispatch::Parallel(size) => size > 1
            && connection_visit_batch_rule(rows, migration, size),
    }
}

}
