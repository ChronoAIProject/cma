verus! {

pub open spec fn authority_eligible(role: AuthorityRole, row: AuthorityObservation) -> bool {
    (role is LatestPresent) == (row.presence is Present)
}

pub open spec fn authority_precedes(
    role: AuthorityRole, a: AuthorityObservation, i: int, b: AuthorityObservation, j: int,
) -> bool {
    if role is FirstAbsent {
        a.fence < b.fence || (a.fence == b.fence && i <= j)
    } else {
        a.fence > b.fence || (a.fence == b.fence && j <= i)
    }
}

pub open spec fn authority_selection(
    rows: Seq<AuthorityObservation>, seen: usize, role: AuthorityRole, winner: Option<usize>,
) -> bool {
    &&& (winner.is_none() <==> forall|i: int| 0 <= i < seen ==> !authority_eligible(role, #[trigger] rows[i]))
    &&& (winner.is_some() ==> {
        let index = winner.unwrap() as int;
        &&& 0 <= index < seen
        &&& authority_eligible(role, rows[index])
        &&& forall|i: int| 0 <= i < seen && authority_eligible(role, #[trigger] rows[i]) ==>
            authority_precedes(role, rows[index], index, rows[i], i)
    })
}

pub open spec fn authority_witness_rule(
    rows: Seq<AuthorityObservation>, role: AuthorityRole, source: Option<usize>,
) -> bool {
    exists|winner: Option<usize>| {
        &&& #[trigger] authority_selection(rows, rows.len() as usize, role, winner)
        &&& if winner.is_some() {
            source == Some(rows[winner.unwrap() as int].source)
        } else {
            source.is_none()
        }
    }
}

pub open spec fn authority_source_rule<T>(prior: Seq<(usize, T)>, source: usize, first: bool) -> bool {
    first <==> forall|i: int| 0 <= i < prior.len() ==> (#[trigger] prior[i]).0 != source
}

}
