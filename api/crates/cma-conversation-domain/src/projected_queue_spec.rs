verus! {

pub open spec fn queued_origin_rule(origin: Option<u64>, held: bool, row: u64, open: bool) -> bool {
    !open <==> origin is Some && (!held || origin->Some_0 >= row)
}

pub open spec fn queued_source_rule(sequence: u64, through: u64, held: bool, certified: bool) -> bool {
    certified <==> held && 1 <= sequence <= through
}

pub open spec fn projected_queue_rule(
    rows: Seq<u64>, through: u64, queued: usize, limit: usize, same_content: bool, projected: bool,
) -> bool {
    projected <==> same_content && rows.len() == queued && queued <= limit
        && (forall |i: int| 0 <= i < rows.len() ==> 1 <= #[trigger] rows[i] <= through)
        && (forall |i: int, j: int| 0 <= i < j < rows.len() ==> #[trigger] rows[i] < #[trigger] rows[j])
}

}
