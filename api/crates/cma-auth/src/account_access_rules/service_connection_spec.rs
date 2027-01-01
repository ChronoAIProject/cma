verus! {

pub open spec fn connection_rank(row: ConnectionCandidate) -> int {
    if row.exact_id { 0 }
    else if row.source is Personal { 1 }
    else if row.source is Organization { 2 }
    else { 3 }
}

pub open spec fn first_connection(
    rows: Seq<ConnectionCandidate>, start: int, rank: int, found: Option<usize>,
) -> bool {
    match found {
        Some(n) => {
            &&& start <= n < rows.len()
            &&& connection_rank(rows[n as int]) == rank
            &&& forall |j: int| start <= j < n ==> connection_rank(#[trigger] rows[j]) != rank
        },
        None => forall |j: int| start <= j < rows.len() ==> connection_rank(#[trigger] rows[j]) != rank,
    }
}

pub open spec fn service_connection_rule(
    rows: Seq<ConnectionCandidate>, for_key: bool, result: Option<usize>,
) -> bool {
    if rows.len() == 0 {
        result is None
    } else {
        exists |i: int| 0 <= i < rows.len() && {
            let row = #[trigger] rows[i];
            let admitted = for_key || match row.source {
                ConnectionSource::Personal => true,
                ConnectionSource::Organization { allowed } => allowed,
                ConnectionSource::Unspecified => false,
            };
            &&& forall |j: int| 0 <= j < i ==> connection_rank(row) < connection_rank(#[trigger] rows[j])
            &&& forall |j: int| i < j < rows.len() ==> connection_rank(row) <= connection_rank(#[trigger] rows[j])
            &&& row.active && admitted ==> result == Some(i as usize)
            &&& !row.active ==> result is None
            &&& !admitted ==> result is None
        }
    }
}

}
